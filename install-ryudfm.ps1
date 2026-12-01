# Install ryudfm from a GitHub release: native Windows x64.
#
#   gh release download ryudfm-v0.1.0 -R Seiraiyu/ryucad -p install-ryudfm.ps1 -O install-ryudfm.ps1
#   Get-Content -Raw install-ryudfm.ps1 | Invoke-Expression
#
# ryudfm's releases are tagged ryudfm-vX.Y.Z, apart from ryucad's vX.Y.Z,
# so GitHub's "latest" release is never ryudfm's: with no version given,
# this installs the newest ryudfm release that isn't a pre-release.
#
# Environment:
#   RYUDFM_VERSION          version or tag to install: 0.1.0, v0.1.0 or
#                           ryudfm-v0.1.0 (default: the newest release)
#   RYUDFM_HOME             install root (default: ~\.ryudfm); the binary goes in bin\
#   RYUDFM_NO_MODIFY_PATH   set to 1 to leave the user PATH alone
#   GH_TOKEN, GITHUB_TOKEN  a token for a private repository (else `gh auth token`)
#   RYUDFM_DOWNLOAD_BASE    a directory laid out as <base>\releases (the API's
#                           list of releases) and <base>\download\<tag>\<asset>;
#                           used by tests
#   RYUDFM_TEST_RUN_ERROR   a Windows error code the first run of the binary
#                           fails with, as an antivirus' block does; used by tests
#
# Runs in the caller's session under `iex`, so it never calls `exit`.

function Install-Ryudfm {
    # An installer talks to the person running it.
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidUsingWriteHost', '')]
    param()
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'Seiraiyu/ryucad'
    $api = "https://api.github.com/repos/$repo"

    if ($env:OS -ne 'Windows_NT') {
        throw 'install-ryudfm.ps1 is for Windows; on Linux, macOS and WSL use install-ryudfm.sh'
    }
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
        throw "no ryudfm build for Windows $($env:PROCESSOR_ARCHITECTURE). Supported: Windows x64"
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
    $base = $env:RYUDFM_DOWNLOAD_BASE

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
        return ("ryudfm-install: an antivirus (Microsoft Defender, or another) blocked ryudfm.exe " +
            "as a threat (Windows error $code), so nothing was installed" +
            $(if ($restored) { ' and the previous ryudfm was put back' } else { '' }) + '. ' +
            "ryudfm $version's binary is unsigned, and such a detection is believed to be a false positive (#1157). " +
            'See Windows Security, Virus & threat protection, Protection history, for the detection; ' +
            'it can be reported at https://www.microsoft.com/wdsi/filesubmission. Once it is allowed, run this installer again.')
    }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("ryudfm-install-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        # Which version: the newest ryudfm release, newest first as the
        # API lists them, drafts and pre-releases left out.
        $tag = $env:RYUDFM_VERSION
        if (-not $tag) {
            if ($base) {
                $releases = Get-Content -Raw (Join-Path $base 'releases') | ConvertFrom-Json
            } else {
                try {
                    $releases = Invoke-RestMethod -UseBasicParsing -Uri "$api/releases?per_page=100" -Headers $headers
                } catch { throw (Get-Unreachable $api) }
            }
            foreach ($r in $releases) {
                if ("$($r.tag_name)".StartsWith('ryudfm-v') -and -not $r.draft -and -not $r.prerelease) {
                    $tag = $r.tag_name
                    break
                }
            }
            if (-not $tag) { throw 'no ryudfm release yet; set RYUDFM_VERSION to a pre-release''s tag' }
        }
        if (-not $tag.StartsWith('ryudfm-v')) {
            if ($tag.StartsWith('v')) { $tag = "ryudfm-$tag" } else { $tag = "ryudfm-v$tag" }
        }
        $version = $tag.Substring('ryudfm-v'.Length)
        $asset = "ryudfm-$version-$target.zip"
        Write-Host "ryudfm-install: installing ryudfm $version for $target"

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
        $home_ = $env:RYUDFM_HOME
        if (-not $home_) { $home_ = Join-Path $env:USERPROFILE '.ryudfm' }
        $bin = Join-Path $home_ 'bin'
        New-Item -ItemType Directory -Force -Path $bin | Out-Null
        $exe = Join-Path $bin 'ryudfm.exe'
        if (Test-Path $exe) { & $exe daemon stop --all *> $null }
        Clear-OldCopy $exe
        $previous = Move-Aside $exe
        # The new binary's first run comes before anything else of the
        # user's is touched (PATH), so an antivirus' block (#1157,
        # #1197) is undone by removing it and putting the previous one back.
        try {
            Copy-Item (Join-Path $tmp "ryudfm-$version-$target\ryudfm.exe") $exe
            if ($env:RYUDFM_TEST_RUN_ERROR) {
                throw (New-Object ComponentModel.Win32Exception ([int]$env:RYUDFM_TEST_RUN_ERROR))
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

        # PATH: the user's, which needs no admin rights, and this session's.
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $parts = @()
        if ($userPath) { $parts = $userPath -split ';' | Where-Object { $_ } }
        if ($parts -notcontains $bin) {
            if ($env:RYUDFM_NO_MODIFY_PATH -eq '1') {
                Write-Host "ryudfm-install: add $bin to your PATH"
            } else {
                [Environment]::SetEnvironmentVariable('Path', (($parts + $bin) -join ';'), 'User')
                Write-Host "ryudfm-install: added $bin to your user PATH; new terminals will find ryudfm"
            }
        }
        if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }

        & $exe version
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

Install-Ryudfm
