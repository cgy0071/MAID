& {
    $ErrorActionPreference = 'Stop'
    $version = '0.12.0-rc.2'
    $name = "MAID-$version-windows-x64.zip"
    $download = "https://github.com/cgy0071/MAID/releases/download/v$version"
    $root = Join-Path $env:LOCALAPPDATA "MAID-Preview\$version"
    $launcher = Join-Path $root 'MAID-Preview.cmd'
    if (Test-Path -LiteralPath $root) {
        Write-Host "Preview folder already exists. Open $launcher"
        return
    }
    $stage = Join-Path $env:LOCALAPPDATA "MAID-Preview\download-$([guid]::NewGuid())"
    [void][IO.Directory]::CreateDirectory($stage)
    $zip = Join-Path $stage $name
    Invoke-WebRequest -UseBasicParsing -Uri "$download/$name" -OutFile $zip
    $checksum = '4ca16de25ed62ca5eb35ff26159ab46b62d3d30a10e00f67e455b8170bbcd2cd'
    if (($checksum -split '\s+')[0] -ne (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash) {
        throw 'Preview checksum mismatch.'
    }
    $package = Join-Path $stage 'package'
    Expand-Archive -LiteralPath $zip -DestinationPath $package
    if (!(Test-Path -LiteralPath (Join-Path $package 'MAID-Preview.cmd'))) { throw 'Missing preview launcher.' }
    [IO.Directory]::Move($package,$root)
    Remove-Item -LiteralPath $zip
    [IO.Directory]::Delete($stage)
    Write-Host "Preview installed. PATH unchanged. Open $launcher"
}
