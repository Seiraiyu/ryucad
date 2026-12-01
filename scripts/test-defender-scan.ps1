# Tests scripts\defender-scan.ps1. Windows only.
#
#   scripts\test-defender-scan.ps1 [-Shell powershell|pwsh]
#
# The parsing cases use stand-ins for MpCmdRun.exe (RYU_DEFENDER_MPCMDRUN),
# so they run whatever this machine's Defender does. Two cases use the real
# Defender, on a clean file and on the EICAR test file, and are skipped
# where it can't scan (RYU_REQUIRE_DEFENDER=1 fails them instead).

[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidUsingWriteHost', '')]
# $Shell is read inside Invoke-Scan.
[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSReviewUnusedParameter', 'Shell')]
param(
    [string]$Shell = 'powershell'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$scan = Join-Path $root 'scripts\defender-scan.ps1'
$work = Join-Path ([IO.Path]::GetTempPath()) ("defender-test-" + [Guid]::NewGuid())
New-Item -ItemType Directory $work | Out-Null
$failures = 0

# Runs the scan in a fresh child shell: its output and whether it passed.
function Invoke-Scan($files, $mpCmdRun) {
    $saved = [Environment]::GetEnvironmentVariable('RYU_DEFENDER_MPCMDRUN')
    [Environment]::SetEnvironmentVariable('RYU_DEFENDER_MPCMDRUN', $mpCmdRun)
    $ErrorActionPreference = 'Continue'
    try {
        $quoted = ($files | ForEach-Object { "'$_'" }) -join ' '
        $out = & $Shell -NoProfile -Command "& '$scan' $quoted -NoUpdate; exit `$LASTEXITCODE" 2>&1 | Out-String
        $status = $LASTEXITCODE
    } finally {
        [Environment]::SetEnvironmentVariable('RYU_DEFENDER_MPCMDRUN', $saved)
    }
    return @{ Out = $out; Ok = ($status -eq 0) }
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

# A stand-in for MpCmdRun.exe: prints the given lines and exits with a code.
function Write-StandIn($name, $lines, $code) {
    $path = Join-Path $work "$name.cmd"
    $body = @('@echo off') + ($lines | ForEach-Object { "echo $_" }) + "exit /b $code"
    Set-Content -Path $path -Value $body -Encoding Ascii
    return $path
}

try {
    $file = Join-Path $work 'clean.exe'
    Copy-Item (Join-Path $env:SystemRoot 'System32\PING.EXE') $file
    $other = Join-Path $work 'other.exe'
    Copy-Item $file $other

    $clean = Write-StandIn 'clean' @('Scan starting...', 'Scan finished.', 'Scanning the file found no threats.') 0
    $r = Invoke-Scan @($file, $other) $clean
    Test-Case 'clean files pass' $r.Ok $r
    Test-Case 'each clean file is named' ($r.Out -match 'clean\.exe: no threats' -and $r.Out -match 'other\.exe: no threats') $r

    $detect = Write-StandIn 'detect' @('Scan starting...', 'Scan finished.', 'Scanning the file found 1 threats.',
        '----------------------------- Threat information ------------------------------',
        'Threat                  : Trojan:Win32/Bearfoos.A!ml', 'Resources               : 1 total') 2
    $r = Invoke-Scan @($file) $detect
    Test-Case 'a detection fails' (-not $r.Ok) $r
    Test-Case 'a detection names the threat' ($r.Out -match 'Trojan:Win32/Bearfoos\.A!ml') $r
    Test-Case 'a detection names the file and its SHA-256' ($r.Out -match 'clean\.exe' -and $r.Out -match (Get-FileHash -Algorithm SHA256 $file).Hash.ToLowerInvariant()) $r
    Test-Case 'a detection says what to do' ($r.Out -match 'wdsi/filesubmission') $r

    $broken = Write-StandIn 'broken' @('CmdTool: Failed with hr = 0x800106ba.') 2
    $r = Invoke-Scan @($file) $broken
    Test-Case 'a Defender that can''t scan passes' $r.Ok $r
    Test-Case 'a Defender that can''t scan is a warning' ($r.Out -match '::warning::' -and $r.Out -match 'could not scan') $r

    $r = Invoke-Scan @($file) (Join-Path $work 'no-such-MpCmdRun.exe')
    Test-Case 'no Defender passes' $r.Ok $r
    Test-Case 'no Defender is a warning' ($r.Out -match '::warning::' -and $r.Out -match 'nothing was scanned') $r

    $r = Invoke-Scan @((Join-Path $work 'missing.exe')) $clean
    Test-Case 'a file that isn''t there fails' ((-not $r.Ok) -and $r.Out -match 'no such file') $r

    # The real Defender.
    $require = $env:RYU_REQUIRE_DEFENDER -eq '1'
    $r = Invoke-Scan @($file) $null
    if ($r.Out -match '::warning::') {
        if ($require) { Test-Case 'the real Defender scans (RYU_REQUIRE_DEFENDER=1)' $false $r }
        else { Write-Host 'skip the real Defender: it is not here or cannot scan' }
    } else {
        Test-Case 'the real Defender passes a clean file' ($r.Ok -and $r.Out -match 'no threats') $r
        # The EICAR test file, in two halves so this script is never taken for it.
        $eicar = Join-Path $work 'eicar.com'
        try {
            [IO.File]::WriteAllText($eicar, ('X5O!P%@AP[4\PZX54(P^)7CC)7}$EICAR-' + 'STANDARD-ANTIVIRUS-TEST-FILE!$H+H*'))
            Start-Sleep -Seconds 2
        } catch { Write-Host "skip EICAR: it could not be written ($($_.Exception.Message))" }
        if (Test-Path $eicar) {
            $r = Invoke-Scan @($eicar) $null
            Test-Case 'the real Defender detects EICAR' ((-not $r.Ok) -and $r.Out -match 'EICAR') $r
        } else {
            Write-Host 'skip EICAR: real-time protection removed it before the scan'
        }
    }
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

if ($failures -ne 0) { throw "$failures defender-scan test(s) failed" }
Write-Host 'all defender-scan tests passed'
exit 0
