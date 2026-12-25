<#
.SYNOPSIS
Installs, upgrades and uninstalls a built installer, and checks what is left.

.DESCRIPTION
For CI (.github/workflows/release.yml). It installs for the current user and
uninstalls at the end, so it would remove a Wyndow you have installed: outside
CI it needs -Force.

.EXAMPLE
./packaging/installer/test.ps1 -Version 1.0.0
#>
param(
    # The version of dist/wyndow-<version>-x64-setup.exe.
    [Parameter(Mandatory)][string]$Version,
    [switch]$Force
)
$ErrorActionPreference = 'Stop'
if (-not $env:CI -and -not $Force) {
    throw 'this installs and uninstalls Wyndow for the current user; pass -Force to run it outside CI'
}

$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$setup = Join-Path $root "dist/wyndow-$Version-x64-setup.exe"
if (-not (Test-Path $setup)) { throw "$setup does not exist" }

$app = Join-Path $env:LOCALAPPDATA 'Programs\Wyndow'
$exe = Join-Path $app 'wyndow.exe'
$log = Join-Path $env:LOCALAPPDATA 'wyndow\wyndow.log'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$work = Join-Path ([IO.Path]::GetTempPath()) "wyndow-installer-test-$PID"
$config = Join-Path $work 'config.yaml'
$seconds = 30

# Every window is ignored, so the runner's desktop is left as it is.
New-Item -ItemType Directory -Force $work | Out-Null
@'
window_rules:
  - commands: [ignore]
    match:
      - window_process: { regex: ".*" }
workspaces:
  - name: "1"
'@ | Set-Content $config
# The installer and the Wyndow it starts inherit this.
$env:WYNDOW_CONFIG = $config

function Wait-For([string]$What, [scriptblock]$Condition) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while (-not (& $Condition)) {
        if ((Get-Date) -gt $deadline) { throw "after $seconds s, still not: $What" }
        Start-Sleep -Milliseconds 200
    }
}

# Runs a silent setup or uninstall. `Start-Process -Wait` would also wait for
# the Wyndow that an upgrade starts.
function Invoke-Setup([string]$Path, [string]$Name) {
    $arguments = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$work\$Name.log`""
    $process = Start-Process $Path -ArgumentList $arguments -PassThru
    $null = $process.Handle # or ExitCode stays empty
    if (-not $process.WaitForExit($seconds * 1000)) {
        $process.Kill($true)
        throw "$Name did not finish in $seconds s"
    }
    if ($process.ExitCode -ne 0) { throw "$Name exited with $($process.ExitCode)" }
}

# The installed wyndow.exe as a command line client.
function Invoke-Wyndow([string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($info)
    $out = $process.StandardOutput.ReadToEndAsync()
    $err = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit($seconds * 1000)) {
        $process.Kill()
        throw "wyndow $Arguments did not finish in $seconds s"
    }
    [pscustomobject]@{ Code = $process.ExitCode; Out = $out.Result; Err = $err.Result }
}

function Get-Wyndow { @(Get-Process wyndow -ErrorAction SilentlyContinue) }

function Test-Answers { (Invoke-Wyndow 'query', 'workspaces').Code -eq 0 }

function Get-PathEntries {
    @("$([Environment]::GetEnvironmentVariable('Path', 'User'))" -split ';' |
        Where-Object { $_.TrimEnd('\') -eq $app })
}

function Assert-Installed {
    $printed = Invoke-Wyndow '--version'
    if ($printed.Code -ne 0 -or $printed.Out.Trim() -cne "wyndow $Version") {
        throw "--version exited with $($printed.Code) and printed '$($printed.Out)$($printed.Err)'"
    }
    $entries = (Get-PathEntries).Count
    if ($entries -ne 1) { throw "the user's PATH has $app $entries times" }
}

try {
    if (Get-Wyndow) { throw 'Wyndow is running; exit it first' }

    'install'
    Invoke-Setup $setup 'install'
    Assert-Installed
    if (Get-Wyndow) { throw 'a first silent install started Wyndow' }

    'upgrade over a running Wyndow'
    Start-Process $exe
    Wait-For 'Wyndow answers on the pipe' { Test-Answers }
    $old = (Get-Wyndow).Id
    Invoke-Setup $setup 'upgrade'
    Wait-For 'a new Wyndow answers on the pipe' {
        $now = @((Get-Wyndow).Id)
        $now.Count -gt 0 -and $now -notcontains $old -and (Test-Answers)
    }
    Assert-Installed

    'rc-report with Wyndow running'
    $report = & (Join-Path $root 'scripts/rc-report.ps1') | Out-String
    $report
    foreach ($line in "version +wyndow $([regex]::Escape($Version))", 'private working set +[\d.]+ MB',
        'handles +\d+', 'GDI objects +\d+', 'USER objects +\d+') {
        if ($report -notmatch $line) { throw "the report has no line like '$line'" }
    }

    'uninstall'
    # What the tray's "Start with Windows" writes.
    # A fresh account, such as CI's, may not have the key yet.
    if (-not (Test-Path $runKey)) { New-Item $runKey -Force | Out-Null }
    Set-ItemProperty $runKey -Name Wyndow -Value "`"$exe`""
    Invoke-Setup (Join-Path $app 'unins000.exe') 'uninstall'
    # The uninstaller goes on in a copy of itself after it returns.
    Wait-For 'the program folder is gone' { -not (Test-Path $app) }
    Wait-For 'no Wyndow is running' { -not (Get-Wyndow) }
    Wait-For 'the PATH entry is gone' { (Get-PathEntries).Count -eq 0 }
    Wait-For 'the Run value is gone' {
        $null -eq (Get-ItemProperty $runKey -Name Wyndow -ErrorAction SilentlyContinue)
    }
    foreach ($kept in $config, $log) {
        if (-not (Test-Path $kept)) { throw "the uninstall removed $kept" }
    }
    'the installer passed'
}
catch {
    foreach ($file in @(Get-ChildItem $work -Filter *.log).FullName + $log) {
        if ($file -and (Test-Path $file)) {
            "----- $file"
            Get-Content $file
        }
    }
    throw
}
finally {
    # Only the copy under test.
    Get-Wyndow | Where-Object Path -eq $exe | Stop-Process -Force
    Remove-Item Env:WYNDOW_CONFIG
}
