& {
    $ErrorActionPreference = 'Stop'
    $version = '0.12.0-rc.3'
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
    $checksum = 'e4866c966dd373f243415fce824de1e018f2bf5dda96100f01dcf21c24145c22'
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
