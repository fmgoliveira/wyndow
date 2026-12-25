# Runs the perf harness on this PC and prints a table to paste into a PR.
#
# Close GlazeWM, komorebi and any running Wyndow first. The run opens test
# windows, sends synthetic key presses and needs an untouched keyboard and mouse
# (about 3 minutes with the default 60 s idle run). Every budget gates here,
# also the ones that are only reported in CI. The table is saved to
# target/bench/report.md.
#
#   pwsh tools/perf.ps1 [-IdleSeconds 600] [-Only open-close]
param([int]$IdleSeconds = 60, [string]$Only = 'all')

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

$managers = Get-Process glazewm, komorebi, wyndow -ErrorAction SilentlyContinue
if ($managers) {
    throw "Close these first: $(($managers.ProcessName | Sort-Object -Unique) -join ', ')"
}

cargo build --release -p wyndow --features bench
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo build --release -p wyndow-bench
if ($LASTEXITCODE) { exit $LASTEXITCODE }

Remove-Item target/bench/*.json -ErrorAction SilentlyContinue
./target/release/wyndow-bench.exe $Only --idle-seconds $IdleSeconds
$result = $LASTEXITCODE

$table = @(
    '| Metric | Measured | Budget | |'
    '|---|---|---|---|'
    foreach ($file in Get-ChildItem target/bench/*.json) {
        foreach ($check in Get-Content $file -Raw | ConvertFrom-Json) {
            $mark = if ($check.passed) { 'ok' } else { 'OVER' }
            '| {0} | {1:0.###} {2} | {3} {2} | {4} |' -f $check.name, $check.value, $check.unit, $check.budget, $mark
        }
    }
    $size = (Get-Item target/release/wyndow.exe).Length / 1MB
    '| wyndow.exe (bench build) | {0:0.00} MB | 4 MB | |' -f $size
)
New-Item -ItemType Directory -Force target/bench | Out-Null
$table | Set-Content target/bench/report.md -Encoding utf8
''
$table
exit $result
