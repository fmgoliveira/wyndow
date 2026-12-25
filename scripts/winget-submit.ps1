<#
.SYNOPSIS
Submits a published Wyndow release to winget with komac.

.DESCRIPTION
Fills the manifests in packaging/winget for the release, validates them and
hands them to `komac submit`, which shows them and asks before opening the pull
request on microsoft/winget-pkgs. Needs komac with a GitHub token
(`komac token update`, a classic token with the public_repo scope), or in
GITHUB_TOKEN. Pre-releases (a version with a "-") do not go to winget (D39).

.EXAMPLE
.\scripts\winget-submit.ps1
.EXAMPLE
.\scripts\winget-submit.ps1 -Version 0.1.0 -DryRun
#>
param(
    # The release's version without the "v". Default: the latest release.
    [string]$Version,
    # Show what would be submitted, and submit nothing.
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

function Assert-NotPreRelease([string]$Value) {
    if ($Value.Contains('-')) { throw "$Value is a pre-release, which does not go to winget" }
}
Assert-NotPreRelease $Version

if (-not (Get-Command komac -ErrorAction SilentlyContinue)) {
    throw 'komac is not installed: winget install RussellBanks.Komac'
}
# `komac token update` keeps it in the Windows Credential Manager.
if (-not $env:GITHUB_TOKEN -and
    -not (cmdkey /list | Select-String -SimpleMatch 'target=github-access-token.komac')) {
    throw 'komac has no GitHub token: run `komac token update` (a classic token with the public_repo scope)'
}

$api = 'https://api.github.com/repos/fmgoliveira/wyndow/releases'
$which = if ($Version) { "tags/v$Version" } else { 'latest' }
$release = Invoke-RestMethod "$api/$which"
$Version = $release.tag_name -replace '^v'
Assert-NotPreRelease $Version

$name = "wyndow-$Version-x64-setup.exe"
$asset = $release.assets | Where-Object name -eq $name
if (-not $asset) { throw "release v$Version has no $name" }
if ($asset.digest -notmatch '^sha256:([0-9a-fA-F]{64})$') { throw "GitHub gives no SHA-256 for $name" }
$sha256 = $Matches[1].ToUpperInvariant()

$cargo = Get-Content -Raw (Join-Path $root 'Cargo.toml')
if ($cargo -notmatch '(?m)^license = "([^"]+)"') { throw 'Cargo.toml names no license' }
$license = $Matches[1]

$out = Join-Path $root "target/winget/$Version"
& (Join-Path $root 'packaging/winget/fill.ps1') -Version $Version -Sha256 $sha256 -License $license -Out $out

winget validate --manifest $out
if ($LASTEXITCODE -ne 0) { throw 'winget rejects the manifests' }

$arguments = @('submit', $out)
if ($DryRun) { $arguments += '--dry-run' }
komac @arguments
if ($LASTEXITCODE -ne 0) { throw "komac failed with exit code $LASTEXITCODE" }
