# Tests install.ps1 against a fake release on disk. Windows only.
#
#   scripts\test-install.ps1 [-Binary target\release\ryucad.exe] [-Shell powershell|pwsh]
#
# Each case runs the installer in a fresh child shell, so Windows
# PowerShell 5.1 and PowerShell 7 can both be tested.

[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidUsingWriteHost', '')]
# $Shell is read inside Invoke-Installer.
[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSReviewUnusedParameter', 'Shell')]
param(
    [string]$Binary = 'target\release\ryucad.exe',
    [string]$Shell = 'powershell'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$installer = Join-Path $root 'install.ps1'
$Binary = (Resolve-Path $Binary).Path
$work = Join-Path ([IO.Path]::GetTempPath()) ("ryucad-test-" + [Guid]::NewGuid())
New-Item -ItemType Directory $work | Out-Null
$failures = 0
$target = 'x86_64-pc-windows-msvc'

function Build-FakeRelease($dir, $bin = $Binary) {
    foreach ($v in @('0.0.9', '0.1.0')) {
        $d = Join-Path $dir "download\v$v"
        $stage = Join-Path $work "stage\ryucad-$v-$target"
        New-Item -ItemType Directory -Force $d, $stage | Out-Null
        Copy-Item $bin (Join-Path $stage 'ryucad.exe')
        # A stand-in for the desktop app: the installer only copies it.
        Copy-Item $Binary (Join-Path $stage 'ryucad-app.exe')
        $zip = Join-Path $d "ryucad-$v-$target.zip"
        Compress-Archive -Path $stage -DestinationPath $zip
        $hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
        Set-Content -Path (Join-Path $d 'SHA256SUMS') -Value "$hash  ryucad-$v-$target.zip"
    }
    Set-Content -Path (Join-Path $dir 'latest') -Value 'v0.1.0'
}

# Run the installer with a fresh USERPROFILE named $name and extra variables.
function Invoke-Installer($name, $base, $vars) {
    $profileDir = Join-Path $work "home-$name"
    New-Item -ItemType Directory -Force $profileDir | Out-Null
    $saved = @{}
    # HOME too: Git reads its global config from there when it is set.
    $all = @{ USERPROFILE = $profileDir; HOME = $profileDir; RYUCAD_DOWNLOAD_BASE = $base; RYUCAD_NO_MODIFY_PATH = '1'; CLAUDE_CONFIG_DIR = ''; RYUCAD_NO_SKILLS = '' }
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
$menuKeys = @('HKCU:\Software\Classes\Directory\shell\ryucad',
              'HKCU:\Software\Classes\Directory\Background\shell\ryucad')
try {
    $good = Join-Path $work 'good'
    Build-FakeRelease $good
    $bad = Join-Path $work 'bad'
    Build-FakeRelease $bad
    # A tampered download: the archive no longer matches its checksum.
    Add-Content -Path (Join-Path $bad "download\v0.1.0\ryucad-0.1.0-$target.zip") -Value 'x'

    $r = Invoke-Installer 'fresh' $good @{ RYUCAD_NO_MODIFY_PATH = '' }
    $exe = Join-Path $r.Home '.ryucad\bin\ryucad.exe'
    Test-Case 'fresh install succeeds' $r.Ok $r
    Test-Case 'binary installed' (Test-Path $exe) $r
    Test-Case 'reports the installed version' ($r.Out -match '"ryucad":') $r
    if (Get-Command git -ErrorAction SilentlyContinue) {
        $driver = & git config -f (Join-Path $r.Home '.gitconfig') diff.ryucad.textconv
        Test-Case 'registers ryucad''s diff driver with Git' ($driver -match '/\.ryucad/bin/ryucad\.exe'' git textconv$') $r
        $merge = & git config -f (Join-Path $r.Home '.gitconfig') merge.ryucad.driver
        Test-Case 'registers ryucad''s merge driver with Git' ($merge -match '/\.ryucad/bin/ryucad\.exe'' git merge-driver %O %A %B %P$') $r
        Test-Case 'says it registered ryucad with Git' ($r.Out -match 'registered .*ryucad\.exe with Git') $r
    }
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    Test-Case 'user PATH gets the bin directory' (($userPath -split ';') -contains (Split-Path $exe)) $r
    $app = Join-Path $r.Home '.ryucad\bin\ryucad-app.exe'
    Test-Case 'app installed' (Test-Path $app) $r
    $command = (Get-Item -Path "$($menuKeys[0])\command").GetValue('')
    Test-Case '"Open in ryucad" runs the installed app on the folder' ($command -eq "`"$app`" `"%V`"") $r
    Test-Case '"Open in ryucad" on a folder''s background too' (Test-Path "$($menuKeys[1])\command") $r
    # Agent skills (ryucad 49): installed by default, stamped and marked.
    $skills = Join-Path $r.Home '.claude\skills'
    Test-Case 'agent skills installed by default' ((Test-Path (Join-Path $skills 'ryucad-start\SKILL.md')) -and (Test-Path (Join-Path $skills 'ryucad-start\.ryucad-skill'))) $r
    Test-Case 'the installed SKILL.md is stamped with ryucad''s version' ((Test-Path (Join-Path $skills 'ryucad-start\SKILL.md')) -and (Get-Content -Raw (Join-Path $skills 'ryucad-start\SKILL.md')) -match '(?m)^  ryucad-version: "') $r
    Test-Case 'says where the skills went, and which' ($r.Out -match 'installed the ryucad skills in .*\.claude\\skills \(.*ryucad-start.*\); ryucad docs prints them too') $r
    # Before the reinstall: a user's own skill, and a stray file in ours.
    $mine = Join-Path $skills 'mine'
    New-Item -ItemType Directory -Force $mine, (Join-Path $skills 'ryucad-start') | Out-Null
    Set-Content -NoNewline -Path (Join-Path $mine 'SKILL.md') -Value 'mine'
    Set-Content -Path (Join-Path $skills 'ryucad-start\stray.md') -Value 'stray'
    $r = Invoke-Installer 'fresh' $good @{ RYUCAD_NO_MODIFY_PATH = '' }
    $count = @([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ -eq (Split-Path $exe) }).Count
    Test-Case 'reinstall adds no second PATH entry' ($r.Ok -and $count -eq 1) $r
    Test-Case 'a reinstall replaces ryucad''s skills whole' ((Test-Path (Join-Path $skills 'ryucad-start\SKILL.md')) -and -not (Test-Path (Join-Path $skills 'ryucad-start\stray.md'))) $r
    Test-Case 'a reinstall leaves the user''s own skill byte for byte' ((Get-Content -Raw (Join-Path $mine 'SKILL.md')) -ceq 'mine') $r
    $half = @(Get-ChildItem -Force $skills | Where-Object { $_.Name -like '.ryucad-*' }).Count
    Test-Case 'a reinstall leaves no half-written folder' ($half -eq 0) $r

    # Replacing running binaries: long-running stand-ins hold ryucad.exe and
    # the app, as an agent's `watch` and a window left open do.
    $ping = Join-Path $env:SystemRoot 'System32\PING.EXE'
    Copy-Item $ping $exe -Force
    Copy-Item $ping $app -Force
    $running = @($exe, $app | ForEach-Object {
        Start-Process -FilePath $_ -ArgumentList '-n', '60', '127.0.0.1' -WindowStyle Hidden -PassThru
    })
    Start-Sleep -Seconds 1
    $r = Invoke-Installer 'fresh' $good $null
    Test-Case 'replacing a running binary succeeds' ($r.Ok -and $r.Out -match '"ryucad":') $r
    # Again while the first upgrade's moved copies still run: an upgrade
    # never stops halfway on them (#725).
    $r = Invoke-Installer 'fresh' $good $null
    Test-Case 'upgrading again while an earlier upgrade''s copies run succeeds' ($r.Ok -and $r.Out -match '"ryucad":') $r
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
    $r = Invoke-Installer 'fresh' $good @{ RYUCAD_TEST_RUN_ERROR = '225' }
    Test-Case 'a blocked upgrade fails' (-not $r.Ok) $r
    Test-Case 'a blocked upgrade is named an antivirus block' ($r.Out -match 'antivirus' -and $r.Out -match '225') $r
    $left = @(Get-ChildItem -Force (Split-Path $exe) | Where-Object { $_.Name -like '*.old' })
    Test-Case 'a blocked upgrade puts the previous binary back' ((Test-Path $exe) -and $left.Count -eq 0 -and $r.Out -match 'was put back') $r

    foreach ($k in $menuKeys) { Remove-Item -Recurse -Force $k -ErrorAction SilentlyContinue }
    $r = Invoke-Installer 'noapp' $good @{ RYUCAD_NO_APP = '1' }
    Test-Case 'RYUCAD_NO_APP installs the command only' ($r.Ok -and -not (Test-Path (Join-Path $r.Home '.ryucad\bin\ryucad-app.exe'))) $r
    Test-Case 'RYUCAD_NO_APP adds no Explorer entry' (-not (Test-Path $menuKeys[0])) $r

    $r = Invoke-Installer 'pinned' $good @{ RYUCAD_VERSION = '0.0.9' }
    Test-Case 'a pinned version installs' ($r.Ok -and $r.Out -match 'installing ryucad 0\.0\.9') $r
    $r = Invoke-Installer 'missing' $good @{ RYUCAD_VERSION = 'v9.9.9' }
    Test-Case 'a missing version fails' ((-not $r.Ok) -and $r.Out -match 'no ryucad-9\.9\.9') $r

    $r = Invoke-Installer 'corrupt' $bad $null
    Test-Case 'checksum mismatch fails' ((-not $r.Ok) -and $r.Out -match 'checksum mismatch') $r
    Test-Case 'checksum mismatch installs nothing' (-not (Test-Path (Join-Path $r.Home '.ryucad\bin\ryucad.exe'))) $r

    $elsewhere = Join-Path $work 'elsewhere'
    $before = [Environment]::GetEnvironmentVariable('Path', 'User')
    $r = Invoke-Installer 'custom' $good @{ RYUCAD_HOME = $elsewhere }
    Test-Case 'RYUCAD_HOME is honoured' (Test-Path (Join-Path $elsewhere 'bin\ryucad.exe')) $r
    Test-Case 'RYUCAD_NO_MODIFY_PATH leaves the user PATH alone' ([Environment]::GetEnvironmentVariable('Path', 'User') -eq $before) $r
    # Git's global config is a user-wide file too (#1137, as ryueda's #1096).
    Test-Case 'RYUCAD_NO_MODIFY_PATH leaves Git''s global config alone' ((-not (Test-Path (Join-Path $r.Home '.gitconfig'))) -and $r.Out -match 'Git''s global config left alone') $r
    # #1331 (as ryuplm's #1326): nor Explorer's "Open in ryucad", which would
    # point at this home (the noapp case above removed the keys).
    Test-Case 'RYUCAD_NO_MODIFY_PATH leaves "Open in ryucad" alone' (-not (Test-Path $menuKeys[0])) $r
    Test-Case 'RYUCAD_NO_MODIFY_PATH says the registration was left' ($r.Out -match 'the desktop registration is left as it was') $r
    Test-Case 'RYUCAD_NO_MODIFY_PATH still installs the app' (Test-Path (Join-Path $elsewhere 'bin\ryucad-app.exe')) $r
    Test-Case 'RYUCAD_NO_MODIFY_PATH leaves the skills out' ((-not (Test-Path (Join-Path $r.Home '.claude'))) -and $r.Out -match 'agent skills left out') $r

    $r = Invoke-Installer 'noskills' $good @{ RYUCAD_NO_MODIFY_PATH = ''; RYUCAD_NO_APP = '1'; RYUCAD_NO_SKILLS = '1' }
    Test-Case 'RYUCAD_NO_SKILLS leaves the skills out' ($r.Ok -and -not (Test-Path (Join-Path $r.Home '.claude'))) $r
    Test-Case 'RYUCAD_NO_SKILLS says how to install them later' ($r.Out -match 'agent skills left out \(RYUCAD_NO_SKILLS=1 or RYUCAD_NO_MODIFY_PATH=1\); install them later with: .*ryucad\.exe skills install') $r

    $foreign = Join-Path $work 'home-foreign\.claude\skills\ryucad-start'
    New-Item -ItemType Directory -Force $foreign | Out-Null
    Set-Content -NoNewline -Path (Join-Path $foreign 'SKILL.md') -Value 'theirs'
    $r = Invoke-Installer 'foreign' $good @{ RYUCAD_NO_MODIFY_PATH = ''; RYUCAD_NO_APP = '1' }
    Test-Case 'a skill folder that isn''t ryucad''s is left alone' ($r.Ok -and (Get-Content -Raw (Join-Path $foreign 'SKILL.md')) -ceq 'theirs' -and -not (Test-Path (Join-Path $foreign '.ryucad-skill'))) $r
    Test-Case 'the install says a skill was left out' ($r.Out -match 'warning: some ryucad skills were not installed') $r
    Test-Case 'the other skills still go in beside it' (Test-Path (Join-Path $work 'home-foreign\.claude\skills\ryucad-parts\.ryucad-skill')) $r

    $cfg = Join-Path $work 'claude-cfg'
    $r = Invoke-Installer 'claudecfg' $good @{ RYUCAD_NO_MODIFY_PATH = ''; RYUCAD_NO_APP = '1'; CLAUDE_CONFIG_DIR = $cfg }
    Test-Case 'CLAUDE_CONFIG_DIR moves the skills' ((Test-Path (Join-Path $cfg 'skills\ryucad-start\SKILL.md')) -and -not (Test-Path (Join-Path $r.Home '.claude'))) $r

    # A ryucad from before 49: no `skills` command, answered as such a
    # ryucad answers it (exit 2, a usage error). A stand-in compiled here
    # with .NET Framework's csc.exe, which every Windows has; everything
    # else it answers with an empty success.
    $csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    $src = Join-Path $work 'older-ryucad.cs'
    $stub = Join-Path $work 'older-ryucad.exe'
    Set-Content -Path $src -Value @'
class OlderRyucad {
    static int Main(string[] args) {
        if (args.Length > 0 && args[0] == "skills") {
            System.Console.WriteLine("{\"error\":{\"code\":\"usage\",\"message\":\"error: unrecognized subcommand 'skills'\"},\"ok\":false,\"warnings\":[]}");
            return 2;
        }
        if (args.Length > 0 && args[0] == "version") {
            System.Console.WriteLine("{\"ok\":true,\"result\":{\"ryucad\":\"0.1.0\"},\"warnings\":[]}");
            return 0;
        }
        System.Console.WriteLine("{\"ok\":true,\"result\":{},\"warnings\":[]}");
        return 0;
    }
}
'@
    & $csc /nologo "/out:$stub" $src | Out-Null
    Test-Case 'csc.exe builds the older stand-in' (Test-Path $stub) @{ Out = "csc: $csc" }
    $older = Join-Path $work 'older'
    Build-FakeRelease $older $stub
    $r = Invoke-Installer 'older' $older @{ RYUCAD_NO_MODIFY_PATH = ''; RYUCAD_NO_APP = '1' }
    Test-Case 'a ryucad without skills still installs' ($r.Ok -and $r.Out -match '"ryucad":"0\.1\.0"') $r
    Test-Case 'and says it ships none' ($r.Out -match 'ryucad 0\.1\.0 ships no agent skills' -and -not (Test-Path (Join-Path $r.Home '.claude'))) $r

    # A ryucad whose `skills` goes wrong in a way no ryucad means to: a line
    # on stderr (an error record under 'Stop' in Windows PowerShell 5.1)
    # and an answer that isn't JSON, with a zero exit.
    $src = Join-Path $work 'broken-ryucad.cs'
    $stub = Join-Path $work 'broken-ryucad.exe'
    Set-Content -Path $src -Value @'
class BrokenRyucad {
    static int Main(string[] args) {
        if (args.Length > 0 && args[0] == "skills") {
            System.Console.Error.WriteLine("ryucad: something went wrong");
            System.Console.WriteLine("not json");
            return 0;
        }
        if (args.Length > 0 && args[0] == "version") {
            System.Console.WriteLine("{\"ok\":true,\"result\":{\"ryucad\":\"0.1.0\"},\"warnings\":[]}");
            return 0;
        }
        System.Console.WriteLine("{\"ok\":true,\"result\":{},\"warnings\":[]}");
        return 0;
    }
}
'@
    & $csc /nologo "/out:$stub" $src | Out-Null
    Test-Case 'csc.exe builds the broken stand-in' (Test-Path $stub) @{ Out = "csc: $csc" }
    $broken = Join-Path $work 'broken'
    Build-FakeRelease $broken $stub
    $r = Invoke-Installer 'broken' $broken @{ RYUCAD_NO_MODIFY_PATH = ''; RYUCAD_NO_APP = '1' }
    Test-Case 'a skills step that fails still installs' ($r.Ok -and $r.Out -match '"ryucad":"0\.1\.0"') $r
    Test-Case 'and warns to run ryucad skills install' ($r.Out -match 'warning: couldn''t install the agent skills; run: ryucad skills install' -and $r.Out -notmatch 'installed the ryucad skills') $r

    $r = Invoke-Installer 'arm' $good @{ PROCESSOR_ARCHITECTURE = 'ARM64' }
    Test-Case 'unsupported platform fails' ((-not $r.Ok) -and $r.Out -match 'no ryucad build for Windows ARM64') $r
    # A first install blocked: no binary and no PATH entry are left.
    $r = Invoke-Installer 'blocked' $good @{ RYUCAD_NO_MODIFY_PATH = ''; RYUCAD_TEST_RUN_ERROR = '225' }
    $blockedBin = Join-Path $r.Home '.ryucad\bin'
    Test-Case 'a blocked install fails' (-not $r.Ok) $r
    Test-Case 'a blocked install says what blocked it' ($r.Out -match 'antivirus' -and $r.Out -match 'wdsi/filesubmission') $r
    Test-Case 'a blocked install leaves no binary' (-not (Test-Path (Join-Path $blockedBin 'ryucad.exe'))) $r
    Test-Case 'a blocked install leaves no PATH entry' (-not (([Environment]::GetEnvironmentVariable('Path', 'User') -split ';') -contains $blockedBin)) $r
    Test-Case 'a blocked install leaves Git''s global config alone' (-not (Test-Path (Join-Path $r.Home '.gitconfig'))) $r
    # Another failure to run isn't called a block.
    $r = Invoke-Installer 'other' $good @{ RYUCAD_TEST_RUN_ERROR = '2' }
    Test-Case 'another failure to run fails' (-not $r.Ok) $r
    Test-Case 'another failure to run is not called an antivirus block' ($r.Out -notmatch 'antivirus') $r
} finally {
    [Environment]::SetEnvironmentVariable('Path', $savedUserPath, 'User')
    foreach ($k in $menuKeys) { Remove-Item -Recurse -Force $k -ErrorAction SilentlyContinue }
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

if ($failures -ne 0) { throw "$failures installer test(s) failed" }
Write-Host 'all installer tests passed'
# The last case's installer failed on purpose; don't let its exit code
# become the script's.
exit 0
