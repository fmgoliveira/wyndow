# Fills the manifest templates beside this script into $Out.
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Sha256,
    [Parameter(Mandatory)][string]$License,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$names = @{
    'version.yaml'      = 'fmgoliveira.Wyndow.yaml'
    'installer.yaml'    = 'fmgoliveira.Wyndow.installer.yaml'
    'locale.en-US.yaml' = 'fmgoliveira.Wyndow.locale.en-US.yaml'
}
foreach ($name in $names.Keys) {
    (Get-Content -Raw (Join-Path $PSScriptRoot $name)).
        Replace('{{VERSION}}', $Version).
        Replace('{{SHA256}}', $Sha256).
        Replace('{{LICENSE}}', $License) |
        Set-Content -NoNewline (Join-Path $Out $names[$name])
}
