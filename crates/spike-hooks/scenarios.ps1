# T03 measurement run, about 45 minutes. Run it from a terminal opened with
# "Run as administrator" (the WPR trace needs it), with GlazeWM exited.
#
#   pwsh crates/spike-hooks/scenarios.ps1 [-Minutes 10] [-Out <dir>]
#
# First the cloak checks (you answer two questions per window), then four hook
# scenarios. Each beeps before it starts and says what to do meanwhile.
param(
    [double] $Minutes = 10,
    [string] $Out = (Join-Path $env:TEMP 'wyndow-spike')
)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot '..\..\target\release\spike-hooks.exe' | Resolve-Path
if (Get-Process glazewm, komorebi -ErrorAction SilentlyContinue) { throw 'Exit GlazeWM and komorebi first.' }
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')
if (-not $admin) { Write-Warning 'Not elevated: the WPR trace will be skipped.' }
New-Item -ItemType Directory -Force $Out | Out-Null

Write-Host "`n== Cloak checks ==" -ForegroundColor Cyan
Write-Host 'Open Zen (any window) and a Notepad window with an empty file.'
foreach ($title in 'Notepad', 'Zen Browser') {
    $name = if ($title -eq 'Notepad') { 'Notepad' } else { 'Zen' }
    Read-Host "Press Enter when $name is open. It will vanish for 30 s: check the taskbar and Alt-Tab"
    & $exe cloak $title --seconds 30 2>&1 | Tee-Object -Append (Join-Path $Out 'cloak.log')
    $taskbar = Read-Host "While hidden, was $name still in the taskbar? (y/n)"
    $altTab = Read-Host "While hidden, was $name still in Alt-Tab? (y/n)"
    "$name taskbar=$taskbar alt-tab=$altTab" | Tee-Object -Append (Join-Path $Out 'cloak.log')
}

$scenarios = [ordered]@{
    idle  = 'Do not touch the keyboard or mouse. Minimise the Claude app and close anything that animates.'
    type  = 'Type continuously into Notepad.'
    mouse = 'Keep moving the mouse. Do not click or type.'
    video = 'Play a video in Zen, then do not touch anything.'
}
foreach ($label in $scenarios.Keys) {
    Write-Host "`n== $label ($Minutes min) ==" -ForegroundColor Cyan
    Write-Host $scenarios[$label] -ForegroundColor Yellow
    Read-Host 'Press Enter when ready; measuring starts 15 s later'
    [console]::Beep(880, 300)
    $trace = $admin -and $label -eq 'idle'
    if ($trace) { wpr -start CPU -filemode }
    & $exe run $label --minutes $Minutes --delay 15 --out (Join-Path $Out 'hooks.md')
    if ($trace) { wpr -stop (Join-Path $Out 'idle.etl') }
    [console]::Beep(660, 300); [console]::Beep(660, 300)
}
Write-Host "`nDone. Results in $Out. Start GlazeWM again if you like." -ForegroundColor Green
