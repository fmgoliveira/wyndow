# T02 follow-up: does the animation drop frames when every processor is busy?
# Moves the spike's own test window with GlazeWM exited. About 2 minutes.
#
#   pwsh crates/spike-anim/load.ps1 [-Out <dir>]
param([string] $Out = (Join-Path $env:TEMP 'wyndow-spike'))
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot '..\..\target\release\spike-anim.exe' | Resolve-Path
if (Get-Process glazewm, komorebi -ErrorAction SilentlyContinue) { throw 'Exit GlazeWM and komorebi first.' }
New-Item -ItemType Directory -Force $Out | Out-Null

$backdrop = Start-Process $exe -ArgumentList 'backdrop' -PassThru
$source = Start-Process $exe -ArgumentList 'source' -PassThru
$load = $null
try {
    Start-Sleep -Seconds 2
    $load = Start-Process $exe -ArgumentList 'load', '--seconds', '300' -PassThru -NoNewWindow
    Start-Sleep -Seconds 3
    foreach ($case in @(
            @{ Label = 'load, normal priority'; Variant = 'a'; Priority = 'normal' }
            @{ Label = 'load, high priority'; Variant = 'a'; Priority = 'high' }
            @{ Label = 'load, normal priority'; Variant = 'b'; Priority = 'normal' }
        )) {
        & $exe run --variant $case.Variant --priority $case.Priority --title 'spike-anim source' `
            --from '120,250,1100,900' --to '1500,450,1200,1000' --backdrop --warm 0 --released 0 `
            --label $case.Label --out (Join-Path $Out 'load.md')
    }
} finally {
    foreach ($p in $load, $source, $backdrop) {
        if ($p) { Stop-Process -Id $p.Id -Confirm:$false -ErrorAction SilentlyContinue }
    }
}
