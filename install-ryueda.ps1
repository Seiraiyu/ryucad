# Install ryueda from a GitHub release: native Windows x64.
#
#   gh release download ryueda-v0.1.0 -R Seiraiyu/ryucad -p install-ryueda.ps1 -O install-ryueda.ps1
#   Get-Content -Raw install-ryueda.ps1 | Invoke-Expression
#
# ryueda's releases are tagged ryueda-vX.Y.Z, apart from ryucad's vX.Y.Z,
# so GitHub's "latest" release is never ryueda's: with no version given,
# this installs the newest ryueda release that isn't a pre-release.
#
# Environment:
#   RYUEDA_VERSION          version or tag to install: 0.1.0, v0.1.0 or
#                           ryueda-v0.1.0 (default: the newest release)
#   RYUEDA_HOME             install root (default: ~\.ryueda); the binary goes in bin\
#   RYUEDA_NO_MODIFY_PATH   set to 1 to leave the user PATH alone, and Git's
#                           global config and the "Open in ryueda" entries
#                           with it (#1332)
#   RYUEDA_NO_GIT_CONFIG    set to 1 to leave Git's global config alone (no
#                           `ryueda git install --global`: try-outs, CI caches)
#   RYUEDA_NO_APP           set to 1 to install the ryueda command only, not
#                           the desktop app
#   RYUEDA_NO_SKILLS        set to 1 to leave the agent skills out; by default
#                           they go in ~/.claude/skills (CLAUDE_CONFIG_DIR's
#                           skills when that is set). RYUEDA_NO_MODIFY_PATH=1
#                           leaves them out too
#   GH_TOKEN, GITHUB_TOKEN  a token for a private repository (else `gh auth token`)
#   RYUEDA_DOWNLOAD_BASE    a directory laid out as <base>\releases (the API's
#                           list of releases) and <base>\download\<tag>\<asset>;
#                           used by tests
#   RYUEDA_TEST_RUN_ERROR   a Windows error code the first run of the binary
#                           fails with, as an antivirus' block does; used by tests
#
# Runs in the caller's session under `iex`, so it never calls `exit`.

function Install-Ryueda {
    # An installer talks to the person running it.
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidUsingWriteHost', '')]
    param()
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'Seiraiyu/ryucad'
    $api = "https://api.github.com/repos/$repo"

    if ($env:OS -ne 'Windows_NT') {
        throw 'install-ryueda.ps1 is for Windows; on Linux, macOS and WSL use install-ryueda.sh'
    }
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
        throw "no ryueda build for Windows $($env:PROCESSOR_ARCHITECTURE). Supported: Windows x64"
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
    $base = $env:RYUEDA_DOWNLOAD_BASE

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
        return ("ryueda-install: an antivirus (Microsoft Defender, or another) blocked ryueda.exe " +
            "as a threat (Windows error $code), so nothing was installed" +
            $(if ($restored) { ' and the previous ryueda was put back' } else { '' }) + '. ' +
            "ryueda $version's binary is unsigned, and such a detection is believed to be a false positive (#1157). " +
            'See Windows Security, Virus & threat protection, Protection history, for the detection; ' +
            'it can be reported at https://www.microsoft.com/wdsi/filesubmission. Once it is allowed, run this installer again.')
    }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("ryueda-install-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        # Which version: the newest ryueda release, newest first as the
        # API lists them, drafts and pre-releases left out.
        $tag = $env:RYUEDA_VERSION
        if (-not $tag) {
            if ($base) {
                $releases = Get-Content -Raw (Join-Path $base 'releases') | ConvertFrom-Json
            } else {
                try {
                    $releases = Invoke-RestMethod -UseBasicParsing -Uri "$api/releases?per_page=100" -Headers $headers
                } catch { throw (Get-Unreachable $api) }
            }
            foreach ($r in $releases) {
                if ("$($r.tag_name)".StartsWith('ryueda-v') -and -not $r.draft -and -not $r.prerelease) {
                    $tag = $r.tag_name
                    break
                }
            }
            if (-not $tag) { throw 'no ryueda release yet; set RYUEDA_VERSION to a pre-release''s tag' }
        }
        if (-not $tag.StartsWith('ryueda-v')) {
            if ($tag.StartsWith('v')) { $tag = "ryueda-$tag" } else { $tag = "ryueda-v$tag" }
        }
        $version = $tag.Substring('ryueda-v'.Length)
        $asset = "ryueda-$version-$target.zip"
        Write-Host "ryueda-install: installing ryueda $version for $target"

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
        $home_ = $env:RYUEDA_HOME
        if (-not $home_) { $home_ = Join-Path $env:USERPROFILE '.ryueda' }
        $bin = Join-Path $home_ 'bin'
        New-Item -ItemType Directory -Force -Path $bin | Out-Null
        $exe = Join-Path $bin 'ryueda.exe'
        if (Test-Path $exe) { & $exe daemon stop --all *> $null }
        Clear-OldCopy $exe
        $previous = Move-Aside $exe
        # The new binary's first run comes before anything else of the
        # user's is touched (Git's config, the app, the registry, PATH), so an antivirus' block (#1157,
        # #1197) is undone by removing it and putting the previous one back.
        try {
            Copy-Item (Join-Path $tmp "ryueda-$version-$target\ryueda.exe") $exe
            if ($env:RYUEDA_TEST_RUN_ERROR) {
                throw (New-Object ComponentModel.Win32Exception ([int]$env:RYUEDA_TEST_RUN_ERROR))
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
        # git diff and git merge read ryueda's files through ryueda: its
        # textconv and merge driver, in the user's Git config.
        if ($env:RYUEDA_NO_GIT_CONFIG -eq '1' -or $env:RYUEDA_NO_MODIFY_PATH -eq '1') {
            Write-Host "ryueda-install: Git's global config left alone; for git diff and merge of ryueda files run: $exe git install --global"
        } elseif (Get-Command git -ErrorAction SilentlyContinue) {
            & $exe git install --global *> $null
            if ($LASTEXITCODE -eq 0) {
                Write-Host "ryueda-install: registered $exe with Git (global diff.ryueda.textconv, merge.ryueda.driver)"
            } else {
                Write-Host 'ryueda-install: warning: couldn''t register ryueda with Git; run: ryueda git install --global'
            }
        }

        # Agent skills (ryueda 15.F): the guides agents load, written by the
        # binary itself; `ryueda docs` prints the same text.
        if ($env:RYUEDA_NO_SKILLS -eq '1' -or $env:RYUEDA_NO_MODIFY_PATH -eq '1') {
            Write-Host "ryueda-install: agent skills left out (RYUEDA_NO_SKILLS=1 or RYUEDA_NO_MODIFY_PATH=1); install them with: $exe skills install"
        } else {
            $skills = & $exe skills install 2> $null
            if ($LASTEXITCODE -eq 0) {
                $answer = ($skills | Out-String | ConvertFrom-Json).result
                Write-Host "ryueda-install: installed the ryueda skills in $($answer.dir) (ryueda docs prints them too)"
                if (@($answer.skipped).Count -gt 0) {
                    Write-Host "ryueda-install: warning: some skills were not installed: a folder of the same name isn't ryueda's: $skills"
                }
            } else {
                Write-Host 'ryueda-install: warning: couldn''t install the agent skills; run: ryueda skills install'
            }
        }

        # The desktop app, unless only the command is wanted, and "Open in
        # ryueda" on folders and folder backgrounds.
        $appSrc = Join-Path $tmp "ryueda-$version-$target\ryueda-app.exe"
        if ($env:RYUEDA_NO_APP -eq '1') {
            Write-Host 'ryueda-install: RYUEDA_NO_APP=1: the desktop app is not installed'
        } elseif (Test-Path $appSrc) {
            $app = Join-Path $bin 'ryueda-app.exe'
            Clear-OldCopy $app
            $null = Move-Aside $app
            Copy-Item $appSrc $app
            Clear-OldCopy $app
            # #1332 (as ryuplm's #1326): Explorer has one "Open in ryueda", the
            # user's; an install told to leave the environment alone leaves it too.
            if ($env:RYUEDA_NO_MODIFY_PATH -eq '1') {
                Write-Host "ryueda-install: RYUEDA_NO_MODIFY_PATH=1: the desktop registration is left as it was; run $app directly"
            } else {
                foreach ($key in @('HKCU:\Software\Classes\Directory\shell\ryueda',
                                   'HKCU:\Software\Classes\Directory\Background\shell\ryueda')) {
                    New-Item -Path "$key\command" -Force | Out-Null
                    Set-Item -Path $key -Value 'Open in ryueda'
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
            if ($env:RYUEDA_NO_MODIFY_PATH -eq '1') {
                Write-Host "ryueda-install: add $bin to your PATH"
            } else {
                [Environment]::SetEnvironmentVariable('Path', (($parts + $bin) -join ';'), 'User')
                Write-Host "ryueda-install: added $bin to your user PATH; new terminals will find ryueda"
            }
        }
        if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }

        & $exe version
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

Install-Ryueda
