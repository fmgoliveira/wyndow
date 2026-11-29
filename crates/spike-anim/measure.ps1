# T02 measurement run. Exit GlazeWM first and do not touch the PC while it runs.
#
#   cargo build --release -p spike-anim
#   pwsh crates/spike-anim/measure.ps1 [-Apps zen,wezterm,explorer,code,settings] [-Out <dir>]
#
# For each app: starts it with dummy content, then for variants A and B records a
# clip of one move there and back, and runs the full measurement. The primary
# monitor is covered by a plain backdrop so recordings show only the test window.
param(
    [string[]] $Apps = @('zen', 'wezterm', 'explorer', 'code', 'settings'),
    [string] $Out = (Join-Path $env:TEMP 'wyndow-spike'),
    # Only the clips and the hidden-content check, to see that every app works.
    [switch] $Quick,
    # Leave the window visible during the move, to see what cloaking changes.
    [switch] $NoCloak
)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot '..\..\target\release\spike-anim.exe' | Resolve-Path
$ffmpeg = (Get-Command ffmpeg -ErrorAction SilentlyContinue).Source
if (-not $ffmpeg) { $ffmpeg = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links\ffmpeg.exe' }
if (Get-Process glazewm, komorebi -ErrorAction SilentlyContinue) { throw 'Exit GlazeWM and komorebi first.' }
New-Item -ItemType Directory -Force $Out | Out-Null
$work = Join-Path $Out 'work'
New-Item -ItemType Directory -Force $work | Out-Null

# Visible bounds in screen pixels, on the primary monitor.
# Defaults fit a 2880x1800 primary monitor.
$from = '120,250,1100,900'
$to = '1500,450,1200,1000'

function Start-TestApp([string] $app) {
    switch ($app) {
        'zen' {
            $profileDir = Join-Path $work 'zen-profile'
            New-Item -ItemType Directory -Force $profileDir | Out-Null
            @(
                'user_pref("zen.welcome-screen.seen", true);'
                'user_pref("browser.aboutwelcome.enabled", false);'
                'user_pref("browser.shell.checkDefaultBrowser", false);'
                'user_pref("datareporting.policy.dataSubmissionPolicyBypassNotification", true);'
            ) | Set-Content (Join-Path $profileDir 'user.js')
            $page = Join-Path $work 'zen.html'
            @'
<!doctype html><title>wyndow-spike-zen</title>
<body style="margin:0;background:#1d3557;color:#fff;font:48px sans-serif">
<canvas id="c"></canvas>
<script>
const c = document.getElementById('c'), g = c.getContext('2d'); let n = 0;
(function draw() {
  c.width = innerWidth; c.height = innerHeight; n++;
  g.fillStyle = '#e63946'; g.fillRect(n * 8 % c.width, 0, 60, c.height);
  g.fillStyle = '#fff'; g.font = '64px sans-serif';
  g.fillText(`${c.width} x ${c.height}   frame ${n}`, 40, 100);
  requestAnimationFrame(draw);
})();
</script>
'@ | Set-Content $page
            Start-Process 'C:\Program Files\Zen Browser\zen.exe' -ArgumentList '-no-remote', '-profile', "`"$profileDir`"", "`"$page`""
            return 'wyndow-spike-zen'
        }
        'wezterm' {
            Start-Process 'C:\Program Files\WezTerm\wezterm-gui.exe' -ArgumentList 'start', '--always-new-process', '--', 'cmd.exe', '/k', 'title wyndow-spike-wez && ping -t 127.0.0.1'
            return 'wyndow-spike-wez'
        }
        'explorer' {
            $folder = Join-Path $work 'wyndow-spike-explorer'
            New-Item -ItemType Directory -Force $folder | Out-Null
            1..12 | ForEach-Object { Set-Content (Join-Path $folder "dummy-$_.txt") 'dummy' }
            Start-Process explorer.exe -ArgumentList "`"$folder`""
            return 'wyndow-spike-explorer'
        }
        'code' {
            $folder = Join-Path $work 'wyndow-spike-code'
            New-Item -ItemType Directory -Force $folder | Out-Null
            Set-Content (Join-Path $folder 'dummy.txt') 'dummy'
            Start-Process "$env:LOCALAPPDATA\Programs\Microsoft VS Code\Code.exe" -ArgumentList '--new-window', '--disable-workspace-trust', '--user-data-dir', "`"$work\code-data`"", '--extensions-dir', "`"$work\code-extensions`"", "`"$folder`""
            return 'wyndow-spike-code'
        }
        'settings' {
            Start-Process 'ms-settings:display'
            return 'Settings'
        }
        default { throw "unknown app $app" }
    }
}

function Stop-TestApp([string] $app) {
    $match = @{ zen = 'zen-profile'; code = 'code-data'; wezterm = 'wyndow-spike-wez' }[$app]
    if ($match) {
        Get-CimInstance Win32_Process |
            Where-Object { $_.CommandLine -like "*$match*" -and $_.Name -match '^(zen|Code|wezterm-gui)\.exe$' } |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force -Confirm:$false -ErrorAction SilentlyContinue }
    } elseif ($app -eq 'explorer') {
        (New-Object -ComObject Shell.Application).Windows() |
            Where-Object { $_.LocationName -eq 'wyndow-spike-explorer' } | ForEach-Object { $_.Quit() }
    } else {
        Stop-Process -Name SystemSettings -Force -Confirm:$false -ErrorAction SilentlyContinue
    }
}

$backdrop = Start-Process $exe -ArgumentList 'backdrop' -PassThru
try {
    foreach ($app in $Apps) {
        $title = Start-TestApp $app
        # A new browser profile takes a while to draw its first page.
        Start-Sleep -Seconds $(if ($app -eq 'zen') { 20 } else { 8 })
        foreach ($v in 'a', 'b') {
            Write-Host "=== $app, variant $v"
            $common = @('run', '--variant', $v, '--title', $title, '--from', $from, '--to', $to, '--backdrop', '--label', $app)
            if ($NoCloak) { $common += '--no-cloak' }
            $record = Start-Process $ffmpeg -PassThru -NoNewWindow -RedirectStandardError (Join-Path $Out "$app-$v.ffmpeg.log") -ArgumentList @(
                '-y', '-loglevel', 'error', '-f', 'lavfi', '-i', 'ddagrab=framerate=60:output_idx=0:offset_x=60:offset_y=190:video_size=2760x1320',
                '-t', '9', '-vf', '"hwdownload,format=bgra,scale=1280:-2"', '-c:v', 'libx264', '-crf', '28', '-pix_fmt', 'yuv420p', "`"$Out\$app-$v.mp4`"")
            Start-Sleep -Milliseconds 800
            & $exe @common --once --shots (Join-Path $Out "shots\$app-$v") 2>&1 | Tee-Object -Append (Join-Path $Out 'run.log')
            $record.WaitForExit()
            Start-Sleep -Seconds 2
            if ($Quick) { continue }
            & $exe @common --out (Join-Path $Out 'results.md') 2>&1 | Tee-Object -Append (Join-Path $Out 'run.log')
            Start-Sleep -Seconds 2
        }
        Stop-TestApp $app
        Start-Sleep -Seconds 2
    }
} finally {
    Stop-Process -Id $backdrop.Id -Confirm:$false -ErrorAction SilentlyContinue
}
Write-Host "Done. Results in $Out"
