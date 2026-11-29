# T03 measurement run. Run it from a terminal opened with "Run as
# administrator" (the WPR trace needs it), with GlazeWM exited.
#
#   pwsh crates/spike-hooks/scenarios.ps1 [-Only type,mouse,video] [-Out <dir>]
#
# First the cloak checks (you answer two questions per window), then four hook
# scenarios. Each beeps before it starts and says what to do meanwhile. The two
# that need you at the keyboard are short: their rates per second are what count.
# -Only runs just the named scenarios, without the cloak checks.
param(
    [string[]] $Only,
    [string] $Out = (Join-Path $env:TEMP 'wyndow-spike')
)
$ErrorActionPreference = 'Stop'
# `pwsh script.ps1 -Only a,b` passes one string, so split it here.
$Only = @($Only -split ',' | Where-Object { $_ })
$unknown = @($Only | Where-Object { $_ -notin 'idle', 'type', 'mouse', 'video' })
if ($unknown) { throw "Unknown scenario: $($unknown -join ', '). Use idle, type, mouse or video." }
$exe = Join-Path $PSScriptRoot '..\..\target\release\spike-hooks.exe' | Resolve-Path
if (Get-Process glazewm, komorebi -ErrorAction SilentlyContinue) { throw 'Exit GlazeWM and komorebi first.' }
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')
New-Item -ItemType Directory -Force $Out | Out-Null

if (-not $Only) {
    Write-Host "`n== Cloak checks ==" -ForegroundColor Cyan
    Write-Host 'Open one Zen window and a Notepad window with an empty file.'
    foreach ($title in 'Notepad', 'Zen Browser') {
        $name = if ($title -eq 'Notepad') { 'Notepad' } else { 'Zen' }
        Read-Host "Press Enter when $name is open. It will vanish for 30 s: check the taskbar and Alt-Tab"
        & $exe cloak $title --seconds 30 2>&1 | Tee-Object -Append (Join-Path $Out 'cloak.log')
        $taskbar = Read-Host "While hidden, was $name still in the taskbar? (y/n)"
        $altTab = Read-Host "While hidden, was $name still in Alt-Tab? (y/n)"
        "$name taskbar=$taskbar alt-tab=$altTab" | Tee-Object -Append (Join-Path $Out 'cloak.log')
    }
}

$scenarios = [ordered]@{
    idle  = @{ Minutes = 10; Do = 'Do not touch the keyboard or mouse. Minimise the Claude app and close anything that animates.' }
    type  = @{ Minutes = 2; Do = 'Type continuously into Notepad.' }
    mouse = @{ Minutes = 2; Do = 'Keep moving the mouse. Do not click or type.' }
    video = @{ Minutes = 10; Do = 'Play a video in Zen, then do not touch anything.' }
}
foreach ($label in $scenarios.Keys) {
    if ($Only -and $label -notin $Only) { continue }
    $minutes = $scenarios[$label].Minutes
    Write-Host "`n== $label ($minutes min) ==" -ForegroundColor Cyan
    Write-Host $scenarios[$label].Do -ForegroundColor Yellow
    Read-Host 'Press Enter when ready; measuring starts 15 s later'
    [console]::Beep(880, 300)
    $trace = $label -eq 'idle' -and $admin
    if ($label -eq 'idle' -and -not $admin) { Write-Warning 'Not elevated: the WPR trace is skipped.' }
    if ($trace) { wpr -start CPU -filemode }
    & $exe run $label --minutes $minutes --delay 15 --out (Join-Path $Out 'hooks.md')
    if ($trace) { wpr -stop (Join-Path $Out 'idle.etl') }
    [console]::Beep(660, 300); [console]::Beep(660, 300)
}
Write-Host "`nDone. Results in $Out. Start GlazeWM again if you like." -ForegroundColor Green
