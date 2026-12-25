# Tests of scripts/rc-report.ps1 and scripts/winget-submit.ps1, run by CI.
$ErrorActionPreference = 'Stop'
$scripts = Split-Path $PSScriptRoot -Parent

$report = & (Join-Path $scripts 'rc-report.ps1') -LogFolder (Join-Path $PSScriptRoot 'log') | Out-String
$report
foreach ($expected in @(
        'Log from 2026-12-01 to 2026-12-02'
        '2026-12-01 +1 ERROR, 1 WARN'
        '2026-12-02 +0 ERROR, 2 WARN'
        '2x WARN wyndow::core: window N did not move'
        'Starts: 2'
        'Panics: 1'
        'Restored windows: 1'
    )) {
    if ($report -notmatch $expected) { throw "the report has no line like '$expected'" }
}
if ($report -match 'secret') { throw 'the report shows a debug line' }

function Assert-Refused([string]$Message, [scriptblock]$Run) {
    try { & $Run }
    catch {
        if ("$_" -notmatch $Message) { throw "expected '$Message', got '$_'" }
        return
    }
    throw "expected '$Message', got no error"
}
$submit = Join-Path $scripts 'winget-submit.ps1'
Assert-Refused 'is a pre-release' { & $submit -Version 1.0.0-rc.1 -DryRun }

# The token check, against the runner's own Credential Manager. Never on a
# person's PC, where it would touch komac's real token.
if ($env:CI) {
    function komac { throw 'komac must not be reached' }
    $env:GITHUB_TOKEN = $null
    Assert-Refused 'komac has no GitHub token' { & $submit -Version 0.0.0 -DryRun }
    cmdkey /generic:github-access-token.komac /user:test /pass:test | Out-Null
    try {
        # Past the check: it then finds no release 0.0.0.
        Assert-Refused '404|Not Found' { & $submit -Version 0.0.0 -DryRun }
    }
    finally {
        cmdkey /delete:github-access-token.komac | Out-Null
    }
}
'the release scripts passed'
