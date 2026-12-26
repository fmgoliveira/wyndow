<#
.SYNOPSIS
Measures what touchpad gestures (T52) cost on this PC, and asks how they feel.

.DESCRIPTION
About five minutes. It asks the running Wyndow to exit, runs a build with
gestures instead, and at the end starts the usual Wyndow again. The config's
startup and shutdown commands run at each change. The config is
only read: a copy in a temp folder has gestures turned on and off.

Build first: cargo build --release -p wyndow
#>
param(
    # Only the CPU measurement and one question, about three minutes.
    [switch]$CpuOnly,
    [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\wyndow.exe'),
    [string]$Usual = (Join-Path $env:LOCALAPPDATA 'Programs\Wyndow\wyndow.exe'),
    [string]$Config = (Join-Path $env:USERPROFILE '.config\wyndow\config.yaml'),
    [string]$Out = (Join-Path (Get-Location) $(if ($CpuOnly) { 'gestures-cpu.txt' } else { 'gestures-results.txt' }))
)
$ErrorActionPreference = 'Stop'
$invariant = [cultureinfo]::InvariantCulture
$utf8 = New-Object System.Text.UTF8Encoding $false
$results = New-Object System.Collections.Generic.List[string]
function Note([string]$Text) { $results.Add($Text); Write-Host $Text }

foreach ($file in $Exe, $Usual, $Config) {
    if (-not (Test-Path $file)) { throw "not found: $file" }
}
$Exe = (Resolve-Path $Exe).Path
$own = [IO.File]::ReadAllText($Config)
if ($own -match '(?m)^gestures\s*:') { throw 'the config already has a gestures section' }
# A folder of its own: Wyndow watches the folder its config is in.
$folder = Join-Path $env:TEMP ('wyndow-gestures-' + [guid]::NewGuid().ToString('N'))
[void](New-Item -ItemType Directory $folder)
$copy = Join-Path $folder 'config.yaml'
function Set-Gestures([bool]$On) {
    $value = if ($On) { 'true' } else { 'false' }
    [IO.File]::WriteAllText($copy, $own.TrimEnd() + "`n`ngestures:`n  enabled: $value`n", $utf8)
}

$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad'
function Test-Nothing {
    $now = Get-ItemProperty $key
    ($now.ThreeFingerSlideEnabled -eq 0) -and ($now.FourFingerSlideEnabled -eq 0)
}
if (-not (Test-Nothing)) {
    Start-Process 'ms-settings:devices-touchpad'
    Write-Host 'In the Settings window that opened, set the three- and four-finger Swipes to Nothing.'
    Write-Host 'Remember how they were: you put them back at the end.'
    while (-not (Test-Nothing)) { [void](Read-Host 'Press Enter once both are on Nothing') }
}

$native = Add-Type -Name Cycles -Namespace WyndowCheck -PassThru -MemberDefinition @'
[DllImport("kernel32.dll")]
public static extern bool QueryProcessCycleTime(System.IntPtr process, out ulong cycles);
[DllImport("user32.dll")]
public static extern bool GetCursorPos(out long point);
'@
$mhz = Get-ItemPropertyValue 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -Name '~MHz'

function Stop-Wyndow {
    if (Get-Process wyndow -ErrorAction SilentlyContinue) {
        Start-Process $Exe -ArgumentList 'command', 'wm-exit' -Wait
        Get-Process wyndow -ErrorAction SilentlyContinue | Wait-Process -Timeout 15
        # Its shutdown commands run on without it.
        Start-Sleep 3
    }
}

# One finger circling: percent of one core, and how much of the time it moved.
function Measure-Block($Process, [int]$Seconds) {
    $from = [uint64]0; $to = [uint64]0; $point = [long]0; $before = [long]0
    [void]$native::GetCursorPos([ref]$before)
    $moved = 0
    [void]$native::QueryProcessCycleTime($Process.Handle, [ref]$from)
    $watch = [Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $Seconds * 4; $i++) {
        Start-Sleep -Milliseconds 250
        [void]$native::GetCursorPos([ref]$point)
        if ($point -ne $before) { $moved++ }
        $before = $point
    }
    [void]$native::QueryProcessCycleTime($Process.Handle, [ref]$to)
    $cost = ($to - $from) / ($mhz * 1e6 * $watch.Elapsed.TotalSeconds) * 100
    [pscustomobject]@{ Cost = $cost; Moved = $moved / ($Seconds * 4) }
}

try {
    Stop-Wyndow
    Set-Gestures $false
    $process = Start-Process $Exe -ArgumentList '--config', "`"$copy`"" -PassThru
    Start-Sleep 4
    if ($process.HasExited) { throw 'the test build did not start' }
    [void]$process.Handle

    Note "build: $Exe"
    Note "processor: $mhz MHz"
    Write-Host "`nCPU, about two minutes. Move ONE finger in circles on the touchpad,"
    Write-Host 'steadily, over this window, until it says stop.'
    [void](Read-Host 'Press Enter, then start circling')
    Start-Sleep 2
    $costs = @{ $false = @(); $true = @() }
    foreach ($on in $false, $true, $true, $false, $false, $true, $true, $false) {
        Set-Gestures $on
        # Past the reload's toast.
        Start-Sleep 5
        $block = Measure-Block $process 10
        $word = if ($on) { 'on ' } else { 'off' }
        $flaw = if ($block.Moved -lt 0.9) { '  left out: the pointer stopped' } else { '' }
        if (-not $flaw) { $costs[$on] += $block.Cost }
        Note ("gestures {0}: {1} % of one core{2}" -f $word, $block.Cost.ToString('0.000', $invariant), $flaw)
    }
    Write-Host 'STOP circling.'
    if ($costs[$true].Count -ge 3 -and $costs[$false].Count -ge 3) {
        $mean = { param($values) ($values | Measure-Object -Average).Average }
        $more = (& $mean $costs[$true]) - (& $mean $costs[$false])
        Note ('gestures cost {0} % of one core more (limit 0.5)' -f $more.ToString('0.000', $invariant))
    }
    else { Note 'gestures cost: not measured, too many blocks left out' }

    Set-Gestures $true
    if ($CpuOnly) {
        Write-Host "`nGestures are on now. Make a few three- and four-finger swipes, then come back here."
        $question = 'Do they still start as promptly as last time? (y/n, or say what was wrong)'
        Note ("{0}`n  {1}" -f $question, (Read-Host $question))
    }
    else {
    Write-Host @'

Now the feel: try these, then come back to this window and answer.
Have two or more windows open, on two workspaces.

  1. THREE fingers up, slowly, then let go: the next workspace follows. Then down, back here.
  2. Drag up only a little and let go slowly: it springs back.
  3. Drag up a little, hold still two seconds, let go: it springs back.
  4. Rest three fingers without moving, then use one and two fingers as usual: nothing happens.
  5. Two quick swipes up in a row, then two down.
  6. FOUR fingers up slowly: the overview follows. Then four down: it closes.
  7. On a workspace that scrolls, if you use one: three fingers left and right.

'@
    foreach ($question in 'Did 1 follow your fingers without lag or jumps? (y/n, or say what was wrong)',
        'Did 2 and 3 spring back?', 'Did 4 leave everything alone?', 'Were the quick swipes in 5 right?',
        'Did the overview in 6 follow and close?', 'Did 7 follow and land well? (y/n, or skip)',
        'Was the distance right: did it take too much or too little movement?') {
        Note ("{0}`n  {1}" -f $question, (Read-Host $question))
    }
    Note 'monitors:'
    $file = Join-Path $folder 'monitors.json'
    Start-Process $Exe -ArgumentList 'query', 'monitors' -RedirectStandardOutput $file -Wait
    foreach ($found in [regex]::Matches([IO.File]::ReadAllText($file), '"(name|internal)"\s*:\s*("[^"]*"|true|false)')) {
        $results.Add('  ' + $found.Value)
    }
    }
}
finally {
    [IO.File]::WriteAllLines($Out, $results, $utf8)
    try { Stop-Wyndow } catch { Write-Host "The test build is slow to exit: $_" }
    # Through Explorer, or closing this window would end it too.
    Start-Process explorer.exe -ArgumentList "`"$Usual`""
    Remove-Item $folder -Recurse -ErrorAction SilentlyContinue
    Write-Host "`nYour usual Wyndow is starting again. Results: $Out"
    Write-Host 'Now put your three- and four-finger swipes back in Settings.'
}
