# Compatibility entry point for the unified launcher.
& {
    $ErrorActionPreference = 'Stop'
    if ($PSScriptRoot -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'install.ps1'))) {
        & (Join-Path $PSScriptRoot 'install.ps1') -Channel preview
    } else {
        $source = Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1'
        & ([scriptblock]::Create($source)) -Channel preview
    }
}
