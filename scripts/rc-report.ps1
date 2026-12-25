<#
.SYNOPSIS
A short report on a running Wyndow and its log, for a release candidate.

.DESCRIPTION
It only reads. It takes ERROR, WARN and INFO lines from the log and never DEBUG
ones, which is where window titles are.

.EXAMPLE
pwsh scripts/rc-report.ps1
#>
param(
    # Where wyndow.log and wyndow.log.1 are.
    [string]$LogFolder = (Join-Path "$env:LOCALAPPDATA" 'wyndow')
)
$ErrorActionPreference = 'Stop'

function Write-Value([string]$Name, $Value) { '  {0,-20} {1}' -f $Name, $Value }

'Process'
# Command line clients have the same name; the manager is the oldest.
$process = Get-Process wyndow -ErrorAction SilentlyContinue |
    Sort-Object StartTime | Select-Object -First 1
if (-not $process) {
    '  Wyndow is not running'
}
else {
    $version = if ($process.Path) { (& $process.Path --version | Out-String).Trim() }
    Write-Value 'version' $(if ($version) { $version } else { 'unknown' })
    $up = (Get-Date) - $process.StartTime
    Write-Value 'uptime' ('{0}d {1}h {2}m' -f $up.Days, $up.Hours, $up.Minutes)
    $data = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$($process.Id)"
    Write-Value 'private working set' ('{0} MB' -f
        ($data.WorkingSetPrivate / 1MB).ToString('0.0', [cultureinfo]::InvariantCulture))
    Write-Value 'handles' $process.HandleCount
    $user32 = Add-Type -Name Gui -Namespace WyndowReport -PassThru -MemberDefinition @'
[DllImport("user32.dll")]
public static extern uint GetGuiResources(System.IntPtr process, uint flags);
'@
    Write-Value 'GDI objects' $user32::GetGuiResources($process.Handle, 0)
    Write-Value 'USER objects' $user32::GetGuiResources($process.Handle, 1)
}

# Oldest first. A line that does not start like this continues the one before,
# and is left out.
$pattern = '^(?<day>\d{4}-\d\d-\d\d) (?<time>\d\d:\d\d:\d\d)\.\d{3} (?<level>ERROR|WARN|INFO) +(?<text>.*)$'
$lines = @(foreach ($name in 'wyndow.log.1', 'wyndow.log') {
        $file = Join-Path $LogFolder $name
        if (Test-Path $file) {
            foreach ($line in Get-Content $file) {
                if ($line -cmatch $pattern) {
                    [pscustomobject]@{
                        Day = $Matches.day; Time = $Matches.time
                        Level = $Matches.level; Text = $Matches.text
                    }
                }
            }
        }
    })
if ($lines.Count -eq 0) {
    "No log lines in $LogFolder"
    return
}
"Log from $($lines[0].Day) to $($lines[-1].Day)"

$problems = @($lines | Where-Object Level -ne 'INFO')
''
'Errors and warnings per day'
if (-not $problems) { '  none' }
foreach ($day in $problems | Group-Object Day | Sort-Object Name) {
    $errors = @($day.Group | Where-Object Level -eq 'ERROR').Count
    Write-Value $day.Name "$errors ERROR, $($day.Count - $errors) WARN"
}

''
'Most frequent messages (numbers shown as N)'
if (-not $problems) { '  none' }
$problems |
    Group-Object { "$($_.Level) $($_.Text -replace '0x[0-9a-fA-F]+|\d+', 'N')" } |
    Sort-Object @{ Expression = 'Count'; Descending = $true }, Name |
    Select-Object -First 5 |
    ForEach-Object { '  {0,4}x {1}' -f $_.Count, $_.Name }

# The count, and the last few lines themselves.
function Write-Events([string]$Title, [object[]]$Found) {
    ''
    "${Title}: $($Found.Count)"
    foreach ($line in $Found | Select-Object -Last 5) {
        "  $($line.Day) $($line.Time) $($line.Text)"
    }
}
Write-Events 'Starts' @($lines | Where-Object Text -cmatch '^wyndow: wyndow \S+ starting$')
Write-Events 'Panics' @($problems | Where-Object Text -cmatch 'panicked at')
Write-Events 'Restored windows' @($lines | Where-Object Text -cmatch 'restored \d+ window\(s\)')
