# Tests install-ryueda.ps1 against a fake release on disk. Windows only.
#
#   scripts\test-install-ryueda.ps1 [-Binary target\release\ryueda.exe] [-Shell powershell|pwsh]
#
# The fake release holds the given binary under ryueda-v0.0.9,
# ryueda-v0.1.0 and a pre-release, ryueda-v0.2.0-pre.1, listed as GitHub's
# API lists them, newest first, after a newer ryucad release (v0.9.0).
# Each case runs the installer in a fresh child shell, so Windows
# PowerShell 5.1 and PowerShell 7 can both be tested.

[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidUsingWriteHost', '')]
# $Shell is read inside Invoke-Installer.
[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSReviewUnusedParameter', 'Shell')]
param(
    [string]$Binary = 'target\release\ryueda.exe',
    [string]$Shell = 'powershell'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$installer = Join-Path $root 'install-ryueda.ps1'
$Binary = (Resolve-Path $Binary).Path
$work = Join-Path ([IO.Path]::GetTempPath()) ("ryueda-test-" + [Guid]::NewGuid())
New-Item -ItemType Directory $work | Out-Null
$failures = 0
$target = 'x86_64-pc-windows-msvc'

function Write-ReleaseList($dir, $tags) {
    $list = foreach ($t in $tags) {
        [pscustomobject]@{ tag_name = $t; draft = $false; prerelease = $t.Contains('-pre') }
    }
    ConvertTo-Json -InputObject @($list) | Set-Content -Path (Join-Path $dir 'releases')
}

function Build-FakeRelease($dir) {
    foreach ($v in @('0.0.9', '0.1.0', '0.2.0-pre.1')) {
        $d = Join-Path $dir "download\ryueda-v$v"
        $stage = Join-Path $work "stage\ryueda-$v-$target"
        New-Item -ItemType Directory -Force $d, $stage | Out-Null
        Copy-Item $Binary (Join-Path $stage 'ryueda.exe')
        Copy-Item $Binary (Join-Path $stage 'ryueda-app.exe')
        $zip = Join-Path $d "ryueda-$v-$target.zip"
        Compress-Archive -Path $stage -DestinationPath $zip
        $hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
        Set-Content -Path (Join-Path $d 'SHA256SUMS') -Value "$hash  ryueda-$v-$target.zip"
    }
    Write-ReleaseList $dir @('v0.9.0', 'ryueda-v0.2.0-pre.1', 'ryueda-v0.1.0', 'ryueda-v0.0.9')
}

# Run the installer with a fresh USERPROFILE named $name and extra variables.
function Invoke-Installer($name, $base, $vars) {
    $profileDir = Join-Path $work "home-$name"
    New-Item -ItemType Directory -Force $profileDir | Out-Null
    $saved = @{}
    $all = @{ USERPROFILE = $profileDir; HOME = $profileDir; RYUEDA_DOWNLOAD_BASE = $base; RYUEDA_NO_MODIFY_PATH = '1'; CLAUDE_CONFIG_DIR = ''; RYUEDA_NO_SKILLS = '' }
    if ($vars) { foreach ($k in $vars.Keys) { $all[$k] = $vars[$k] } }
    foreach ($k in $all.Keys) {
        $saved[$k] = [Environment]::GetEnvironmentVariable($k)
        [Environment]::SetEnvironmentVariable($k, $all[$k])
    }
    # Windows PowerShell 5.1 turns redirected stderr into terminating errors
    # under 'Stop'; the exit code is what decides.
    $ErrorActionPreference = 'Continue'
    try {
        $out = & $Shell -NoProfile -Command "Get-Content -Raw '$installer' | Invoke-Expression" 2>&1 | Out-String
        $status = $LASTEXITCODE
    } finally {
        foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) }
    }
    return @{ Out = $out; Ok = ($status -eq 0); Home = $profileDir }
}

function Test-Case($label, $cond, $run) {
    if ($cond) {
        Write-Host "ok   $label"
    } else {
        Write-Host "FAIL $label"
        Write-Host ($run.Out -split "`n" | ForEach-Object { "     | $_" } | Out-String)
        $script:failures++
    }
}

$savedUserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
try {
    $menuKeys = @('HKCU:\Software\Classes\Directory\shell\ryueda',
                  'HKCU:\Software\Classes\Directory\Background\shell\ryueda')
    $good = Join-Path $work 'good'
    Build-FakeRelease $good
    $bad = Join-Path $work 'bad'
    Build-FakeRelease $bad
    # A tampered download: the archive no longer matches its checksum.
    Add-Content -Path (Join-Path $bad "download\ryueda-v0.1.0\ryueda-0.1.0-$target.zip") -Value 'x'
    $early = Join-Path $work 'early'
    Build-FakeRelease $early
    Write-ReleaseList $early @('v0.9.0', 'ryueda-v0.2.0-pre.1')

    $r = Invoke-Installer 'fresh' $good @{ RYUEDA_NO_MODIFY_PATH = '' }
    $exe = Join-Path $r.Home '.ryueda\bin\ryueda.exe'
    Test-Case 'fresh install succeeds' $r.Ok $r
    Test-Case 'binary installed' (Test-Path $exe) $r
    Test-Case 'the newest ryueda release, not ryucad''s latest or a pre-release' ($r.Out -match 'installing ryueda 0\.1\.0') $r
    Test-Case 'reports the installed version' ($r.Out -match '"ryueda":') $r
    if (Get-Command git -ErrorAction SilentlyContinue) {
        $textconv = & git config -f (Join-Path $r.Home '.gitconfig') diff.ryueda.textconv
        Test-Case 'registers ryueda''s textconv with Git' ($textconv -match '/\.ryueda/bin/ryueda\.exe'' git textconv$') $r
        $driver = & git config -f (Join-Path $r.Home '.gitconfig') merge.ryueda.driver
        Test-Case 'registers ryueda''s merge driver with Git' ($driver -match '/\.ryueda/bin/ryueda\.exe'' git merge-driver %O %A %B %P$') $r
        Test-Case 'says it registered ryueda with Git' ($r.Out -match 'registered .*ryueda\.exe with Git') $r
    }
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    Test-Case 'user PATH gets the bin directory' (($userPath -split ';') -contains (Split-Path $exe)) $r
    Test-Case 'nothing of ryucad''s is touched' (-not (Test-Path (Join-Path $r.Home '.ryucad'))) $r
    $app = Join-Path $r.Home '.ryueda\bin\ryueda-app.exe'
    Test-Case 'app installed' (Test-Path $app) $r
    $command = (Get-Item -Path "$($menuKeys[0])\command").GetValue('')
    Test-Case '"Open in ryueda" runs the installed app on the folder' ($command -eq "`"$app`" `"%V`"") $r
    Test-Case '"Open in ryueda" on a folder''s background too' (Test-Path "$($menuKeys[1])\command") $r
    $skills = Join-Path $r.Home '.claude\skills'
    Test-Case 'agent skills installed by default' ((Test-Path (Join-Path $skills 'ryueda-start\SKILL.md')) -and (Test-Path (Join-Path $skills 'ryueda-start\.ryueda-skill'))) $r
    Test-Case 'says where the skills went' ($r.Out -match 'installed the ryueda skills in .*\.claude\\skills') $r
    $r = Invoke-Installer 'fresh' $good @{ RYUEDA_NO_MODIFY_PATH = '' }
    $count = @([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ -eq (Split-Path $exe) }).Count
    Test-Case 'reinstall adds no second PATH entry' ($r.Ok -and $count -eq 1) $r
    $copies = @(Get-ChildItem -Force (Join-Path $r.Home '.claude\skills') | Where-Object { $_.Name -like '*ryueda-start*' }).Count
    Test-Case 'a reinstall keeps one copy of each skill' ($copies -eq 1) $r

    # Replacing running binaries: long-running stand-ins hold ryueda.exe and
    # the app, as an agent's `watch` and a window left open do.
    $ping = Join-Path $env:SystemRoot 'System32\PING.EXE'
    Copy-Item $ping $exe -Force
    Copy-Item $ping $app -Force
    $running = @($exe, $app | ForEach-Object {
        Start-Process -FilePath $_ -ArgumentList '-n', '60', '127.0.0.1' -WindowStyle Hidden -PassThru
    })
    Start-Sleep -Seconds 1
    $r = Invoke-Installer 'fresh' $good $null
    Test-Case 'replacing a running binary succeeds' ($r.Ok -and $r.Out -match '"ryueda":') $r
    # Again while the first upgrade's moved copy still runs: an upgrade
    # never stops on it (#725).
    $r = Invoke-Installer 'fresh' $good $null
    Test-Case 'upgrading again while an earlier upgrade''s copies run succeeds' ($r.Ok -and $r.Out -match '"ryueda":') $r
    Test-Case 'that upgrade replaces the app too' ((Get-FileHash $app).Hash -eq (Get-FileHash $Binary).Hash) $r
    foreach ($p in $running) {
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        $p.WaitForExit()
    }
    $r = Invoke-Installer 'fresh' $good $null
    $left = @(Get-ChildItem -Force (Split-Path $exe) | Where-Object { $_.Name -like '*.old' })
    Test-Case 'the next install removes every moved copy' ($r.Ok -and $left.Count -eq 0) $r
    Test-Case 'an upgrade prints no moved copy''s path' ($r.Out -notmatch '\.old') $r
    # An antivirus' block on the first run (#1157, #1197): an upgrade puts
    # the previous binary back and says why.
    $r = Invoke-Installer 'fresh' $good @{ RYUEDA_TEST_RUN_ERROR = '225' }
    Test-Case 'a blocked upgrade fails' (-not $r.Ok) $r
    Test-Case 'a blocked upgrade is named an antivirus block' ($r.Out -match 'antivirus' -and $r.Out -match '225') $r
    $left = @(Get-ChildItem -Force (Split-Path $exe) | Where-Object { $_.Name -like '*.old' })
    Test-Case 'a blocked upgrade puts the previous binary back' ((Test-Path $exe) -and $left.Count -eq 0 -and $r.Out -match 'was put back') $r

    foreach ($k in $menuKeys) { Remove-Item -Recurse -Force $k -ErrorAction SilentlyContinue }
    $r = Invoke-Installer 'noapp' $good @{ RYUEDA_NO_APP = '1' }
    Test-Case 'RYUEDA_NO_APP installs the command only' ($r.Ok -and -not (Test-Path (Join-Path $r.Home '.ryueda\bin\ryueda-app.exe'))) $r
    Test-Case 'RYUEDA_NO_APP adds no Explorer entry' (-not (Test-Path $menuKeys[0])) $r

    foreach ($v in @('0.0.9', 'v0.0.9', 'ryueda-v0.0.9')) {
        $r = Invoke-Installer "pinned-$v" $good @{ RYUEDA_VERSION = $v }
        Test-Case "RYUEDA_VERSION=$v installs 0.0.9" ($r.Ok -and $r.Out -match 'installing ryueda 0\.0\.9') $r
    }
    $r = Invoke-Installer 'prerelease' $good @{ RYUEDA_VERSION = 'ryueda-v0.2.0-pre.1' }
    Test-Case 'a pre-release installs when named' ($r.Ok -and $r.Out -match 'installing ryueda 0\.2\.0-pre\.1') $r
    $r = Invoke-Installer 'missing' $good @{ RYUEDA_VERSION = '9.9.9' }
    Test-Case 'a missing version fails' ((-not $r.Ok) -and $r.Out -match 'no ryueda-9\.9\.9') $r
    $r = Invoke-Installer 'early' $early $null
    Test-Case 'no release yet says to name a pre-release' ((-not $r.Ok) -and $r.Out -match 'no ryueda release yet') $r

    $r = Invoke-Installer 'corrupt' $bad $null
    Test-Case 'checksum mismatch fails' ((-not $r.Ok) -and $r.Out -match 'checksum mismatch') $r
    Test-Case 'checksum mismatch installs nothing' (-not (Test-Path (Join-Path $r.Home '.ryueda\bin\ryueda.exe'))) $r

    $elsewhere = Join-Path $work 'elsewhere'
    $before = [Environment]::GetEnvironmentVariable('Path', 'User')
    $r = Invoke-Installer 'custom' $good @{ RYUEDA_HOME = $elsewhere }
    Test-Case 'RYUEDA_HOME is honoured' (Test-Path (Join-Path $elsewhere 'bin\ryueda.exe')) $r
    Test-Case 'RYUEDA_NO_MODIFY_PATH leaves the user PATH alone' ([Environment]::GetEnvironmentVariable('Path', 'User') -eq $before) $r
    Test-Case 'RYUEDA_NO_MODIFY_PATH leaves Git''s global config alone' ((-not (Test-Path (Join-Path $r.Home '.gitconfig'))) -and $r.Out -match 'Git''s global config left alone') $r
    # #1332 (as ryuplm's #1326): nor Explorer's "Open in ryueda", which would
    # point at this home (the noapp case above removed the keys).
    Test-Case 'RYUEDA_NO_MODIFY_PATH leaves "Open in ryueda" alone' (-not (Test-Path $menuKeys[0])) $r
    Test-Case 'RYUEDA_NO_MODIFY_PATH says the registration was left' ($r.Out -match 'the desktop registration is left as it was') $r
    Test-Case 'RYUEDA_NO_MODIFY_PATH still installs the app' (Test-Path (Join-Path $elsewhere 'bin\ryueda-app.exe')) $r

    Test-Case 'RYUEDA_NO_MODIFY_PATH leaves the skills out' (-not (Test-Path (Join-Path $r.Home '.claude'))) $r
    $r = Invoke-Installer 'noskills' $good @{ RYUEDA_NO_MODIFY_PATH = ''; RYUEDA_NO_SKILLS = '1' }
    Test-Case 'RYUEDA_NO_SKILLS leaves the skills out' ($r.Ok -and -not (Test-Path (Join-Path $r.Home '.claude')) -and $r.Out -match 'RYUEDA_NO_SKILLS=1') $r
    $foreign = Join-Path $work 'home-foreign\.claude\skills\ryueda-start'
    New-Item -ItemType Directory -Force $foreign | Out-Null
    Set-Content -Path (Join-Path $foreign 'SKILL.md') -Value 'mine'
    $r = Invoke-Installer 'foreign' $good @{ RYUEDA_NO_MODIFY_PATH = '' }
    Test-Case 'a skill folder that isn''t ryueda''s is left alone' ($r.Ok -and ((Get-Content (Join-Path $foreign 'SKILL.md')) -eq 'mine') -and $r.Out -match 'some skills were not installed') $r
    $r = Invoke-Installer 'arm' $good @{ PROCESSOR_ARCHITECTURE = 'ARM64' }
    Test-Case 'unsupported platform fails' ((-not $r.Ok) -and $r.Out -match 'no ryueda build for Windows ARM64') $r
    # A first install blocked: no binary and no PATH entry are left.
    $r = Invoke-Installer 'blocked' $good @{ RYUEDA_NO_MODIFY_PATH = ''; RYUEDA_TEST_RUN_ERROR = '225' }
    $blockedBin = Join-Path $r.Home '.ryueda\bin'
    Test-Case 'a blocked install fails' (-not $r.Ok) $r
    Test-Case 'a blocked install says what blocked it' ($r.Out -match 'antivirus' -and $r.Out -match 'wdsi/filesubmission') $r
    Test-Case 'a blocked install leaves no binary' (-not (Test-Path (Join-Path $blockedBin 'ryueda.exe'))) $r
    Test-Case 'a blocked install leaves no PATH entry' (-not (([Environment]::GetEnvironmentVariable('Path', 'User') -split ';') -contains $blockedBin)) $r
    Test-Case 'a blocked install leaves Git''s global config alone' (-not (Test-Path (Join-Path $r.Home '.gitconfig'))) $r
    # Another failure to run isn't called a block.
    $r = Invoke-Installer 'other' $good @{ RYUEDA_TEST_RUN_ERROR = '2' }
    Test-Case 'another failure to run fails' (-not $r.Ok) $r
    Test-Case 'another failure to run is not called an antivirus block' ($r.Out -notmatch 'antivirus') $r
} finally {
    foreach ($k in $menuKeys) { Remove-Item -Recurse -Force $k -ErrorAction SilentlyContinue }
    [Environment]::SetEnvironmentVariable('Path', $savedUserPath, 'User')
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

if ($failures -ne 0) { throw "$failures installer test(s) failed" }
Write-Host 'all ryueda installer tests passed'
# The last case's installer failed on purpose; don't let its exit code
# become the script's.
exit 0
