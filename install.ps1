# Install ryucad from a GitHub release: native Windows x64.
#
#   irm https://github.com/Seiraiyu/ryucad/releases/latest/download/install.ps1 | iex
#
# Environment:
#   RYUCAD_VERSION          tag to install (default: the latest release)
#   RYUCAD_HOME             install root (default: ~\.ryucad); the binary goes in bin\
#   RYUCAD_NO_MODIFY_PATH   set to 1 to leave the user PATH alone, and Git's
#                           global config, the "Open in ryucad" entries and
#                           the agent skills with it (#1331)
#   RYUCAD_NO_GIT_CONFIG    set to 1 to leave Git's global config alone (no
#                           `ryucad git install --global`: try-outs, CI caches)
#   RYUCAD_NO_APP           set to 1 to install the ryucad command only, not the
#                           desktop app
#   RYUCAD_NO_SKILLS        set to 1 to leave the agent skills out; by default
#                           `ryucad skills install` puts them in ~\.claude\skills
#                           ($env:CLAUDE_CONFIG_DIR\skills when that is set)
#   GH_TOKEN, GITHUB_TOKEN  a token for a private repository (else `gh auth token`)
#   RYUCAD_DOWNLOAD_BASE    a directory laid out as <base>\latest and
#                           <base>\download\<tag>\<asset>; used by tests
#   RYUCAD_TEST_RUN_ERROR   a Windows error code the first run of the binary
#                           fails with, as an antivirus' block does; used by tests
#
# Runs in the caller's session under `iex`, so it never calls `exit`.

function Install-Ryucad {
    # An installer talks to the person running it.
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidUsingWriteHost', '')]
    param()
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'Seiraiyu/ryucad'
    $api = "https://api.github.com/repos/$repo"

    if ($env:OS -ne 'Windows_NT') {
        throw 'install.ps1 is for Windows; on Linux, macOS and WSL use install.sh'
    }
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
        throw "no ryucad build for Windows $($env:PROCESSOR_ARCHITECTURE). Supported: Windows x64"
    }
    $target = 'x86_64-pc-windows-msvc'
    # Windows PowerShell 5.1 may default to TLS 1.0.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $token = $env:GH_TOKEN
    if (-not $token) { $token = $env:GITHUB_TOKEN }
    if (-not $token -and (Get-Command gh -ErrorAction SilentlyContinue)) {
        # A gh that isn't logged in writes to stderr, which Windows
        # PowerShell 5.1 turns into a terminating error under 'Stop'.
        try { $t = (& gh auth token 2>$null) } catch { $t = $null }
        if ($LASTEXITCODE -eq 0 -and $t) { $token = "$t".Trim() }
    }
    $headers = @{}
    if ($token) { $headers['Authorization'] = "Bearer $token" }
    $base = $env:RYUCAD_DOWNLOAD_BASE

    function Get-Url($url, $out, $extra) {
        $h = $headers.Clone()
        if ($extra) { foreach ($k in $extra.Keys) { $h[$k] = $extra[$k] } }
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $out -Headers $h
    }
    function Get-Unreachable($what) {
        if ($token) { return "could not reach ${what}: no such release, or the token cannot read $repo" }
        return "could not reach $what. If the repository is private, set GH_TOKEN or run 'gh auth login' first"
    }
    # A running .exe can't be overwritten or deleted, but can be renamed. Each
    # upgrade moves the old one to a name of its own, since an earlier
    # upgrade's copy may still be running (a window left open) and Move-Item
    # can't replace a file in use (#725), and deletes whatever earlier
    # upgrades left that no longer runs; the rest goes next time.
    function Clear-OldCopy($path) {
        $leaf = Split-Path -Leaf $path
        foreach ($f in @(Get-ChildItem -Force -LiteralPath (Split-Path $path) -ErrorAction SilentlyContinue |
                         Where-Object { $_.Name -like "$leaf*.old" })) {
            Remove-Item -Force -LiteralPath $f.FullName -ErrorAction SilentlyContinue
        }
    }
    function Move-Aside($path) {
        if (Test-Path -LiteralPath $path) {
            $aside = "$path." + [Guid]::NewGuid().ToString('N').Substring(0, 8) + '.old'
            Move-Item -Force -LiteralPath $path -Destination $aside
            return $aside
        }
        return $null
    }
    # Whether a failed start of the binary was an antivirus' block:
    # ERROR_VIRUS_INFECTED (225) or ERROR_VIRUS_DELETED (226) anywhere in
    # the exception's chain, or Windows' message for them (#1157).
    function Test-Blocked($record) {
        $e = $record.Exception
        while ($e) {
            if ($e -is [ComponentModel.Win32Exception] -and @(225, 226) -contains $e.NativeErrorCode) { return $true }
            $e = $e.InnerException
        }
        return "$($record.Exception.Message)" -match 'contains a virus|potentially unwanted software'
    }
    # What to say of a block: the error's code, what was undone, what to do.
    function Get-BlockedMessage($record, $version, $restored) {
        $code = 225
        $e = $record.Exception
        while ($e) {
            if ($e -is [ComponentModel.Win32Exception]) { $code = $e.NativeErrorCode; break }
            $e = $e.InnerException
        }
        return ("ryucad-install: an antivirus (Microsoft Defender, or another) blocked ryucad.exe " +
            "as a threat (Windows error $code), so nothing was installed" +
            $(if ($restored) { ' and the previous ryucad was put back' } else { '' }) + '. ' +
            "ryucad $version's binary is unsigned, and such a detection is believed to be a false positive (#1157). " +
            'See Windows Security, Virus & threat protection, Protection history, for the detection; ' +
            'it can be reported at https://www.microsoft.com/wdsi/filesubmission. Once it is allowed, run this installer again.')
    }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("ryucad-install-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        # Which version.
        $tag = $env:RYUCAD_VERSION
        if (-not $tag) {
            if ($base) {
                $tag = (Get-Content -Raw (Join-Path $base 'latest')).Trim()
            } else {
                try {
                    $tag = (Invoke-RestMethod -UseBasicParsing -Uri "$api/releases/latest" -Headers $headers).tag_name
                } catch { throw (Get-Unreachable $api) }
            }
        }
        if (-not $tag.StartsWith('v')) { $tag = "v$tag" }
        $version = $tag.Substring(1)
        $asset = "ryucad-$version-$target.zip"
        Write-Host "ryucad-install: installing ryucad $version for $target"

        # Download the archive and the checksums.
        $zip = Join-Path $tmp $asset
        $sums = Join-Path $tmp 'SHA256SUMS'
        if ($base) {
            $dir = Join-Path (Join-Path $base 'download') $tag
            foreach ($name in @($asset, 'SHA256SUMS')) {
                $src = Join-Path $dir $name
                if (-not (Test-Path $src)) { throw "no $name in release $tag" }
                Copy-Item $src (Join-Path $tmp $name)
            }
        } elseif ($token) {
            # The API's asset endpoint works for private and public repositories.
            try {
                $release = Invoke-RestMethod -UseBasicParsing -Uri "$api/releases/tags/$tag" -Headers $headers
            } catch { throw (Get-Unreachable "release $tag") }
            foreach ($name in @($asset, 'SHA256SUMS')) {
                $a = $release.assets | Where-Object { $_.name -eq $name } | Select-Object -First 1
                if (-not $a) { throw "no $name in release $tag" }
                Get-Url $a.url (Join-Path $tmp $name) @{ Accept = 'application/octet-stream' }
            }
        } else {
            $dl = "https://github.com/$repo/releases/download/$tag"
            try { Get-Url "$dl/$asset" $zip $null } catch { throw (Get-Unreachable "$dl/$asset") }
            Get-Url "$dl/SHA256SUMS" $sums $null
        }

        # Verify before anything is installed.
        $want = $null
        foreach ($line in Get-Content $sums) {
            $f = $line -split '\s+', 2
            if ($f.Count -eq 2 -and $f[1].TrimStart('*') -eq $asset) { $want = $f[0].ToLowerInvariant() }
        }
        if (-not $want) { throw "$asset is not listed in SHA256SUMS" }
        $got = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
        if ($got -ne $want) { throw "checksum mismatch for ${asset}: expected $want, got $got" }

        # Install. A running .exe can't be overwritten but can be renamed.
        Expand-Archive -Path $zip -DestinationPath $tmp -Force
        $home_ = $env:RYUCAD_HOME
        if (-not $home_) { $home_ = Join-Path $env:USERPROFILE '.ryucad' }
        $bin = Join-Path $home_ 'bin'
        New-Item -ItemType Directory -Force -Path $bin | Out-Null
        $exe = Join-Path $bin 'ryucad.exe'
        if (Test-Path $exe) { & $exe daemon stop --all *> $null }
        # The new binary asks again, for daemons of any version, and says
        # which outlived the wait (#1023): an old one never says so.
        $new = Join-Path $tmp "ryucad-$version-$target\ryucad.exe"
        # Its stderr is dropped, never an error record (Windows PowerShell
        # 5.1 throws on one under 'Stop').
        try { $stopped = & $new daemon stop --all 2> $null | Out-String } catch {
            # This is the new binary's very first run: an antivirus' block
            # shows here, with nothing of the user's moved yet (#1197).
            if (Test-Blocked $_) { throw (Get-BlockedMessage $_ $version $null) }
            $stopped = ''
        }
        # One that took the connection and never answered (#1042) is said too.
        if ($stopped -match '"answered":false') {
            Write-Host "ryucad-install: warning: a ryucad daemon didn't stop (not answering) and still runs the old version; end it in Task Manager, then run: ryucad daemon stop --all"
        } elseif ($stopped -match 'still_running') {
            Write-Host "ryucad-install: warning: a ryucad daemon didn't stop and still runs the old version; close its window, or end it in Task Manager, then run: ryucad daemon stop --all"
        }
        Clear-OldCopy $exe
        $previous = Move-Aside $exe
        # The new binary's first run comes before anything else of the
        # user's is touched (Git's config, the app, the registry, PATH), so an antivirus' block (#1157,
        # #1197) is undone by removing it and putting the previous one back.
        try {
            Copy-Item (Join-Path $tmp "ryucad-$version-$target\ryucad.exe") $exe
            if ($env:RYUCAD_TEST_RUN_ERROR) {
                throw (New-Object ComponentModel.Win32Exception ([int]$env:RYUCAD_TEST_RUN_ERROR))
            }
            & $exe version | Out-Null
        } catch {
            if (-not (Test-Blocked $_)) { throw }
            Remove-Item -Force -LiteralPath $exe -ErrorAction SilentlyContinue
            if ($previous) { Move-Item -Force -LiteralPath $previous -Destination $exe -ErrorAction SilentlyContinue }
            throw (Get-BlockedMessage $_ $version $previous)
        }
        # Moved copies go only once the new binary runs, so a blocked
        # install can put the previous one back.
        Clear-OldCopy $exe
        # git diff reads ryucad's files through ryucad: its driver, in the
        # user's Git config.
        # Not when told to leave user-wide settings alone (#1137): an install
        # into another RYUCAD_HOME would re-point every repository's drivers.
        if ($env:RYUCAD_NO_GIT_CONFIG -eq '1' -or $env:RYUCAD_NO_MODIFY_PATH -eq '1') {
            Write-Host "ryucad-install: Git's global config left alone; for git diff and merge of ryucad files run: $exe git install --global"
        } elseif (Get-Command git -ErrorAction SilentlyContinue) {
            & $exe git install --global *> $null
            if ($LASTEXITCODE -eq 0) {
                Write-Host "ryucad-install: registered $exe with Git (global diff.ryucad.textconv, merge.ryucad.driver)"
            } else {
                Write-Host 'ryucad-install: warning: couldn''t register ryucad with Git; run: ryucad git install --global'
            }
        }

        # Agent skills (ryucad 49, design 1436): the guides agents load,
        # written by the binary itself, which knows the folder, marks its
        # own and replaces only those; `ryucad docs` prints the same text.
        # After the first run above, so a blocked install never wrote them.
        # Never a failed install: the binary works without them.
        if ($env:RYUCAD_NO_SKILLS -eq '1' -or $env:RYUCAD_NO_MODIFY_PATH -eq '1') {
            Write-Host "ryucad-install: agent skills left out (RYUCAD_NO_SKILLS=1 or RYUCAD_NO_MODIFY_PATH=1); install them later with: $exe skills install"
        } else {
            # Guarded like the daemon stop above: under 'Stop', Windows
            # PowerShell 5.1 can throw on a native command's stderr, and
            # ConvertFrom-Json throws on what isn't JSON. Either is a warning.
            try {
                $skills = & $exe skills install 2> $null | Out-String
                if ($LASTEXITCODE -eq 0) {
                    $answer = ($skills | ConvertFrom-Json).result
                    if (-not $answer.dir) { throw 'no skills answer' }
                    Write-Host "ryucad-install: installed the ryucad skills in $($answer.dir) ($(@($answer.installed) -join ', ')); ryucad docs prints them too"
                    if (@($answer.skipped).Count -gt 0) {
                        Write-Host 'ryucad-install: warning: some ryucad skills were not installed: a folder of the same name isn''t ryucad''s (it has no .ryucad-skill); move it aside, then run: ryucad skills install'
                    }
                } elseif ($skills -match 'unrecognized subcommand') {
                    Write-Host "ryucad-install: ryucad $version ships no agent skills; a newer ryucad installs them"
                } else {
                    Write-Host 'ryucad-install: warning: couldn''t install the agent skills; run: ryucad skills install'
                }
            } catch {
                Write-Host 'ryucad-install: warning: couldn''t install the agent skills; run: ryucad skills install'
            }
        }

        # The desktop app, unless only the command is wanted, and "Open in
        # ryucad" on folders in Explorer, for this user only (no admin).
        $appSrc = Join-Path $tmp "ryucad-$version-$target\ryucad-app.exe"
        if ($env:RYUCAD_NO_APP -eq '1') {
            Write-Host 'ryucad-install: RYUCAD_NO_APP=1: the desktop app is not installed'
        } elseif (Test-Path $appSrc) {
            $app = Join-Path $bin 'ryucad-app.exe'
            Clear-OldCopy $app
            $null = Move-Aside $app
            Copy-Item $appSrc $app
            Clear-OldCopy $app
            # #1331 (as ryuplm's #1326): Explorer has one "Open in ryucad", the
            # user's; an install told to leave the environment alone leaves it too.
            if ($env:RYUCAD_NO_MODIFY_PATH -eq '1') {
                Write-Host "ryucad-install: RYUCAD_NO_MODIFY_PATH=1: the desktop registration is left as it was; run $app directly"
            } else {
                foreach ($key in @('HKCU:\Software\Classes\Directory\shell\ryucad',
                                   'HKCU:\Software\Classes\Directory\Background\shell\ryucad')) {
                    New-Item -Path "$key\command" -Force | Out-Null
                    Set-Item -Path $key -Value 'Open in ryucad'
                    Set-ItemProperty -Path $key -Name 'Icon' -Value "`"$app`""
                    Set-Item -Path "$key\command" -Value "`"$app`" `"%V`""
                }
            }
        }

        # PATH: the user's, which needs no admin rights, and this session's.
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $parts = @()
        if ($userPath) { $parts = $userPath -split ';' | Where-Object { $_ } }
        if ($parts -notcontains $bin) {
            if ($env:RYUCAD_NO_MODIFY_PATH -eq '1') {
                Write-Host "ryucad-install: add $bin to your PATH"
            } else {
                [Environment]::SetEnvironmentVariable('Path', (($parts + $bin) -join ';'), 'User')
                Write-Host "ryucad-install: added $bin to your user PATH; new terminals will find ryucad"
            }
        }
        if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }

        & $exe version
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

Install-Ryucad
