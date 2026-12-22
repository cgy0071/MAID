# Compatibility entry point for the unified launcher.
[CmdletBinding()]
param(
    [string]$Version,
    [string]$InstallDir,
    [string]$DataDir,
    [switch]$InstallSkill,
    [switch]$NoPath
)

& {
    $ErrorActionPreference = 'Stop'
    if ($PSScriptRoot -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'install.ps1'))) {
        $args = @{}
        if ($Version) { $args.Version = $Version } else { $args.Channel = 'preview' }
        if ($InstallDir) { $args.InstallDir = $InstallDir }
        if ($DataDir) { $args.DataDir = $DataDir }
        if ($InstallSkill) { $args.InstallSkill = $true }
        if ($NoPath) { $args.NoPath = $true }
        & (Join-Path $PSScriptRoot 'install.ps1') @args
    } else {
        $source = Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1'
        $args = @{}
        if ($Version) { $args.Version = $Version } else { $args.Channel = 'preview' }
        if ($InstallDir) { $args.InstallDir = $InstallDir }
        if ($DataDir) { $args.DataDir = $DataDir }
        if ($InstallSkill) { $args.InstallSkill = $true }
        if ($NoPath) { $args.NoPath = $true }
        & ([scriptblock]::Create($source)) @args
    }
}
