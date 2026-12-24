param(
    [Parameter(Mandatory)][string]$Stable,
    [Parameter(Mandatory)][string]$Preview
)
# Exercise the generated CMD and cached PowerShell manager using local release assets.
$ErrorActionPreference = 'Stop'
$sandbox = Join-Path ([IO.Path]::GetTempPath()) ("maid channels " + [guid]::NewGuid().ToString('N'))
$root = Join-Path $sandbox 'install'
$data = Join-Path $sandbox 'existing data'
$assets = Join-Path $sandbox 'assets'
$launcher = Join-Path $root 'bin\maid.cmd'
$index = Join-Path $data 'projects.json'
$saved = @(Get-ChildItem Env:MAID_*)
try {
    foreach ($item in $saved) { [Environment]::SetEnvironmentVariable($item.Name,$null,'Process') }
    $env:MAID_NO_UPDATE_CHECK = '1'
    [void][IO.Directory]::CreateDirectory($assets)
    [void][IO.Directory]::CreateDirectory($data)
    foreach ($archive in @($Stable,$Preview)) {
        $file = Get-Item -LiteralPath $archive
        Copy-Item -LiteralPath $file.FullName -Destination $assets
        Copy-Item -LiteralPath ([IO.Path]::ChangeExtension($file.FullName,'sha256')) -Destination $assets
    }
    $env:MAID_TRIAL_ASSETS = $assets
    $env:MAID_TRIAL_STABLE = (Get-Item -LiteralPath $Stable).BaseName -replace '^MAID-|-windows-x64$',''
    $env:MAID_TRIAL_PREVIEW = (Get-Item -LiteralPath $Preview).BaseName -replace '^MAID-|-windows-x64$',''
    $stub = @'
function Invoke-WebRequest([switch]$UseBasicParsing,$Uri,$Method,$TimeoutSec,$ErrorAction,$OutFile) {
    if ($env:MAID_TRIAL_HOST -eq 'offline') { throw 'Unexpected download' }
    if ($Uri.EndsWith('/latest')) {
        return @{BaseResponse=@{ResponseUri=[uri]"https://github.com/cgy0071/MAID/releases/tag/v$env:MAID_TRIAL_STABLE"}}
    }
    if ($Uri.EndsWith('.atom')) {
        if ($env:MAID_TRIAL_NO_RC) {
            return @{Content="<feed><entry><link href='https://github.com/cgy0071/MAID/releases/tag/v$env:MAID_TRIAL_STABLE'/></entry></feed>"}
        }
        return @{Content="<feed><entry><link href='https://github.com/cgy0071/MAID/releases/tag/v$env:MAID_TRIAL_PREVIEW'/></entry></feed>"}
    }
    if ($Uri -match '/MAID-(0\.0\.0(?:-rc\.1)?)-windows-x64\.sha256$') {
        return @{Content=('0' * 64 + "  MAID-$($Matches[1])-windows-x64.zip")}
    }
    $asset = Join-Path $env:MAID_TRIAL_ASSETS ([IO.Path]::GetFileName($Uri))
    if ($OutFile) { Copy-Item -LiteralPath $asset -Destination $OutFile; return }
    return @{Content=[IO.File]::ReadAllText($asset)}
}
'@
    $script = Join-Path $sandbox 'install.ps1'
    $original = [IO.File]::ReadAllText((Resolve-Path "$PSScriptRoot\..\install.ps1"))
    $anchor = 'function Invoke-MaidInstaller {'
    if (-not $original.Contains($anchor)) { throw 'Cannot isolate HTTP requests' }
    $probe = 'function Invoke-MaidInstallerCommand([string]$Executable, [string]$Argument) {'
    $fixture = @'
    if ($env:MAID_TRIAL_HOST) {
        if ($env:MAID_TRIAL_HOST -eq 'offline') { throw 'Unexpected executable invocation' }
        if ($Argument -eq '--diagnose') { return @{ExitCode=0;Output="Host: $env:MAID_TRIAL_HOST"} }
        if ($Argument -eq '--help') { return @{ExitCode=0;Output='--upgrade-host --manage --recovery'} }
        if ($Argument -ne '--version') { throw "Unexpected host operation: $Argument" }
    }
'@
    $original = $original.Replace($probe,"$probe`n$fixture`n")
    [IO.File]::WriteAllText($script,$original.Replace($anchor,"$anchor`n$stub`n"))
    [IO.File]::WriteAllText($index,'{"projects":{"sample":{"repository":"work"}}}')
    $hash = (Get-FileHash -LiteralPath $index).Hash
    function Verify-Channel($number) {
        $reported = & $launcher --version
        if ($LASTEXITCODE -or $reported -cne "MAID $number") { throw "Wrong launcher: $reported" }
        $settings = Get-Content -LiteralPath (Join-Path $root "releases\$number\maid-install.json") -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($settings.index -ne $index -or (Get-FileHash -LiteralPath $index).Hash -ne $hash) { throw 'Index changed' }
    }
    function Verify-ClientDefaults {
        # Execute a sibling copy of the generated CMD with the executable call
        # replaced by a local probe. Read the same channel pointer as the launcher.
        $probePath = Join-Path $root 'bin\client-defaults.cmd'
        $call = '"%~dp0..\releases\%MAID_VERSION%\maid.exe" %*'
        $body = [IO.File]::ReadAllText($launcher)
        if (!$body.Contains($call)) { throw 'Cannot isolate client defaults probe' }
        $probeLine = 'echo %MAID_CODEX_COPY_ON_SELECT%:%CLAUDE_CODE_NO_FLICKER%'
        foreach ($value in @('', '0')) {
            $setup = "set MAID_CODEX_COPY_ON_SELECT=$value" + [Environment]::NewLine +
                     "set CLAUDE_CODE_NO_FLICKER=$value" + [Environment]::NewLine
            [IO.File]::WriteAllText($probePath, $setup + $body.Replace($call,$probeLine))
            $expectedFlags = if ($value) { '0:0' } else { '1:1' }
            $actual = & $probePath | Select-Object -Last 1
            if ($actual -cne $expectedFlags) { throw "Wrong launcher defaults: $actual" }
        }
    }
    & $script -NoPath -InstallDir $root -DataDir $data -Channel preview
    Verify-Channel $env:MAID_TRIAL_PREVIEW
    $manager = Join-Path $root 'bin\manage.ps1'
    $originalHash = (Get-FileHash -LiteralPath $manager).Hash
    $protected = @($launcher, $index, (Join-Path $root 'current.txt'),
        (Join-Path $root "releases\$env:MAID_TRIAL_PREVIEW\maid-install.json"))
    $before = (Get-FileHash -LiteralPath $protected).Hash -join ','
    [IO.File]::WriteAllText($manager, "throw 'old manager'")
    $env:MAID_TRIAL_HOST = 'offline'
    try {
        & ([scriptblock]::Create([IO.File]::ReadAllText($script))) -InstallDir $root -RefreshManagerOnly
    } finally { $env:MAID_TRIAL_HOST = $null }
    if ((Get-FileHash -LiteralPath $manager).Hash -ne $originalHash -or
        ((Get-FileHash -LiteralPath $protected).Hash -join ',') -ne $before) {
        throw 'Manager refresh did not preserve the existing installation'
    }
    Write-Host 'PASS: offline manager refresh with unchanged index, settings, pointer and launcher'
    function Verify-RejectedUpdate($pattern, $number) {
        $ErrorActionPreference = 'Continue'
        $failure = & $launcher update 2>&1
        $code = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
        if (!$code -or "$failure" -notmatch $pattern) { throw "Expected $pattern, got $failure" }
        Verify-Channel $number
    }
    foreach ($track in @('stable','preview')) {
        $env:MAID_TRIAL_HOST = if ($track -eq 'stable') { 'Update ready. 2 live' } else { 'This frontend is older than the background host.' }
        $guidance = & $launcher install $track
        $env:MAID_TRIAL_HOST = $null
        if ($LASTEXITCODE) { throw "Failed to install $track" }
        if ($track -eq 'stable') {
            foreach ($action in @('--upgrade-host --check','--upgrade-host --manage','--recovery','--diagnose')) {
                if (!("$guidance").Contains($action)) { throw "Missing $action in $guidance" }
            }
        } elseif ("$guidance" -match '--upgrade-host' -or "$guidance" -notmatch 'older than the background host') {
            throw "Unsafe downgrade instructions: $guidance"
        }
        $expected = if ($track -eq 'stable') { $env:MAID_TRIAL_STABLE } else { $env:MAID_TRIAL_PREVIEW }
        Verify-Channel $expected
        Verify-ClientDefaults
        & $launcher update
        if ($LASTEXITCODE) { throw "Failed to update $track" }
        Verify-Channel $expected
        if ($track -eq 'stable') {
            $env:MAID_TRIAL_STABLE = '0.0.0'
            try { Verify-RejectedUpdate 'Refusing an automatic downgrade' $expected }
            finally { $env:MAID_TRIAL_STABLE = $expected }
        } else {
            $env:MAID_TRIAL_PREVIEW = '0.0.0-rc.1'
            try { Verify-RejectedUpdate 'Refusing an automatic downgrade' $expected }
            finally { $env:MAID_TRIAL_PREVIEW = $expected }
            $env:MAID_TRIAL_NO_RC = '1'
            try { Verify-RejectedUpdate 'No preview release found' $expected }
            finally { $env:MAID_TRIAL_NO_RC = $null }
        }
    }
    # Damage only the temporary copy. An installed release must not bypass validation.
    [IO.File]::AppendAllText((Join-Path $assets ([IO.Path]::GetFileName($Stable))), 'corrupt')
    try {
        $ErrorActionPreference = 'Continue'
        $failure = & $launcher install stable 2>&1
    } finally { $ErrorActionPreference = 'Stop' }
    if (!$LASTEXITCODE -or "$failure" -notmatch 'SHA-256 verification') { throw 'Expected checksum rejection' }
    Verify-Channel $env:MAID_TRIAL_PREVIEW
    Write-Host 'PASS: switches, updates, rejected downgrades, missing preview and corrupt package; preserved custom index'
} finally {
    foreach ($name in 'MAID_NO_UPDATE_CHECK','MAID_TRIAL_ASSETS','MAID_TRIAL_STABLE','MAID_TRIAL_PREVIEW') {
        [Environment]::SetEnvironmentVariable($name,$null,'Process')
    }
    foreach ($item in $saved) { [Environment]::SetEnvironmentVariable($item.Name,$item.Value,'Process') }
    $dir = Get-Item -LiteralPath $sandbox
    if ($dir.Parent.FullName -eq [IO.Path]::GetTempPath().TrimEnd('\') -and
        $dir.Name -match '^maid channels [0-9a-f]{32}$' -and !($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $dir.FullName -Recurse -Force
    }
}
