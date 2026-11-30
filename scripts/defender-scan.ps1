# Scans files with Microsoft Defender, as a release's Windows binaries are
# before they are published (design 1068; #1157, #1197). Windows only.
#
#   scripts\defender-scan.ps1 <file>... [-NoUpdate]
#
# A detection fails (exit 1), naming the file, its SHA-256 and the threat.
# A machine with no Defender, or one whose Defender can't scan, passes with
# a warning: this is a tripwire, not a proof. Defender on a build machine
# passed ryuplm-v0.1.0-pre.5, which another machine's quarantined.
#
# Environment:
#   RYU_DEFENDER_MPCMDRUN   the MpCmdRun.exe to use; used by tests

[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidUsingWriteHost', '')]
param(
    [Parameter(Mandatory = $true, Position = 0, ValueFromRemainingArguments = $true)]
    [string[]]$Path,
    # Skip the signature update before scanning.
    [switch]$NoUpdate
)
$ErrorActionPreference = 'Stop'

# Defender's command-line scanner: the newest platform's, else the one
# Windows shipped with.
function Find-MpCmdRun {
    if ($env:RYU_DEFENDER_MPCMDRUN) {
        if (Test-Path -LiteralPath $env:RYU_DEFENDER_MPCMDRUN) { return $env:RYU_DEFENDER_MPCMDRUN }
        return $null
    }
    $candidates = @()
    if ($env:ProgramData) {
        $platform = Join-Path $env:ProgramData 'Microsoft\Windows Defender\Platform'
        $candidates += @(Get-ChildItem -Path $platform -Filter MpCmdRun.exe -Recurse -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | ForEach-Object { $_.FullName })
    }
    if ($env:ProgramFiles) { $candidates += (Join-Path $env:ProgramFiles 'Windows Defender\MpCmdRun.exe') }
    foreach ($c in $candidates) { if (Test-Path -LiteralPath $c) { return $c } }
    return $null
}

$files = @()
foreach ($p in $Path) {
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) {
        Write-Host "::error::defender-scan: no such file: $p"
        exit 1
    }
    $files += (Resolve-Path -LiteralPath $p).Path
}

$mp = Find-MpCmdRun
if (-not $mp) {
    Write-Host '::warning::defender-scan: Microsoft Defender (MpCmdRun.exe) is not on this machine; nothing was scanned'
    exit 0
}

# MpCmdRun writes to stderr at times, which Windows PowerShell 5.1 turns
# into terminating errors under 'Stop'; its output and exit code decide.
$ErrorActionPreference = 'Continue'
if (-not $NoUpdate) {
    $null = & $mp -SignatureUpdate 2>&1
    if ($LASTEXITCODE -ne 0) { Write-Host "defender-scan: the signature update failed (exit $LASTEXITCODE); scanning with what is here" }
}
$signatures = 'unknown'
try { $signatures = (Get-MpComputerStatus -ErrorAction Stop).AntivirusSignatureVersion } catch { $signatures = 'unknown' }

$detected = 0
foreach ($f in $files) {
    $out = (& $mp -Scan -ScanType 3 -File $f -DisableRemediation 2>&1 | Out-String)
    $code = $LASTEXITCODE
    $threats = @([regex]::Matches($out, '(?m)^\s*Threat\s*:\s*(\S.*?)\s*$') | ForEach-Object { $_.Groups[1].Value })
    if ($threats.Count -gt 0 -or $out -match 'found [1-9][0-9]* threats?') {
        $detected++
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $f).Hash.ToLowerInvariant()
        $names = $(if ($threats.Count -gt 0) { $threats -join ', ' } else { 'a threat it did not name' })
        Write-Host "::error::defender-scan: Microsoft Defender (signatures $signatures) detects $f (SHA-256 $hash) as $names"
        Write-Host $out
    } elseif ($code -eq 0 -and $out -match 'found no threats') {
        Write-Host "defender-scan: ${f}: no threats (signatures $signatures)"
    } else {
        Write-Host "::warning::defender-scan: Microsoft Defender could not scan $f (exit $code); it was not scanned"
        Write-Host $out
    }
}

if ($detected -ne 0) {
    Write-Host ("defender-scan: $detected file(s) detected. Nothing should be published from this build: file an issue with the " +
        'lines above, and submit each file as a false positive at https://www.microsoft.com/wdsi/filesubmission ' +
        '(docs/claude/ryucad-core.md says how).')
    exit 1
}
exit 0
