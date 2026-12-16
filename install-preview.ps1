& {
    $ErrorActionPreference = 'Stop'
    $version = '0.12.0-rc.4'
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
    $checksum = '9efe5d3a00577f722dd7cb26727d98913409e08bbfe884ece9c39ac498611eb0'
    if (($checksum -split '\s+')[0] -ne (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash) {
        throw 'Preview checksum mismatch.'
    }
    $package = Join-Path $stage 'package'
    Expand-Archive -LiteralPath $zip -DestinationPath $package
    if (!(Test-Path -LiteralPath (Join-Path $package 'MAID-Preview.cmd'))) { throw 'Missing preview launcher.' }
    $stable = Join-Path $env:LOCALAPPDATA 'MAID\workbench'
    $index = Join-Path $stable 'maid-data\projects.json'
    $current = Join-Path $stable 'current.txt'
    $settings = [ordered]@{index=$index}
    if (Test-Path -LiteralPath $current) {
        $active = [IO.File]::ReadAllText($current).Trim()
        if ($active -notmatch '^\d+\.\d+\.\d+([-+][\w.-]+)?$') { throw 'Invalid active MAID version.' }
        $dir = Join-Path $stable "releases\$active"
        $file = Join-Path $dir 'maid-install.json'
        if (Test-Path -LiteralPath $file) {
            $installed = [IO.File]::ReadAllText($file) | ConvertFrom-Json
            foreach ($field in @('index','config')) {
                if ($installed.$field) {
                    $settings[$field] = [IO.Path]::GetFullPath([IO.Path]::Combine($dir,$installed.$field))
                }
            }
        }
    }
    [IO.File]::WriteAllText((Join-Path $package 'maid-install.json'), ($settings | ConvertTo-Json))
    [IO.Directory]::Move($package,$root)
    Remove-Item -LiteralPath $zip
    [IO.Directory]::Delete($stage)
    Write-Host "Preview uses live workspace data. PATH unchanged. Open $launcher"
    Write-Host "For isolated examples, open $root\MAID-Demo.cmd"
}
