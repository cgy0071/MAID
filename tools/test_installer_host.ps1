# Exercise host guidance and release selection without installation or network access.
$ErrorActionPreference = 'Stop'
$tokens = $null
$errors = $null
$tree = [System.Management.Automation.Language.Parser]::ParseFile(
    (Resolve-Path "$PSScriptRoot/../install.ps1").Path, [ref]$tokens, [ref]$errors)
if ($errors) { throw $errors[0] }
$steps = $tree.Find({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Show-MaidHostSteps'
}, $true)
. ([scriptblock]::Create($steps.Extent.Text))
$prepare = $tree.Find({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Prepare-MaidWorkspaceHost'
}, $true)
. ([scriptblock]::Create($prepare.Extent.Text))

function Invoke-MaidInstallerCommand($Executable, $Argument) {
    switch ($Argument) {
        '--help' { return @{ ExitCode=0; Output='--prepare-host-upgrade --upgrade-host --manage --recovery' } }
        '--prepare-host-upgrade' { return @{ ExitCode=0; Output=$fixture } }
        default { throw "Unexpected operation: $Argument" }
    }
}

function Get-Command($Name, $ErrorAction) {
    if ($Name -ne 'maid') { throw "Unexpected command: $Name" }
    if ($resolved) { return @{Source=$resolved;CommandType='Application'} }
}
$expectedLauncher = "C:\Owner's tools\bin\maid.cmd"
foreach ($resolved in @($null, $expectedLauncher, 'E:\Other\maid.cmd')) {
  foreach ($NoPath in @($true, $false)) {
    foreach ($paused in @($true, $false)) {
        $fixture = "Kept this workspace's previous host."
        if ($paused) { $fixture += ' Upgrade target paused: previous plan' }
        $output = Prepare-MaidWorkspaceHost "C:\Owner's tools" $expectedLauncher 3>&1 6>&1 | Out-String
        $switch = $output -match '(?m)--upgrade-host\s*$'
        if ($switch -eq $paused) { throw "Unexpected switch guidance: $output" }
        $short = $resolved -eq $expectedLauncher -or (!$resolved -and !$NoPath)
        $prefix = if ($short) { 'maid' } else { "& 'C:\Owner''s tools\maid.exe'" }
        if (!$output.Contains("$prefix --upgrade-host --check")) { throw "Missing preflight: $output" }
        foreach ($action in @('--upgrade-host --manage','--recovery','--diagnose')) {
            if ($output.Contains("$prefix $action") -eq $paused) { throw "Incorrect guidance: $output" }
        }
        if ($short) {
            if (!$output.Contains('maid --upgrade-host --check') -or $output.Contains('maid.exe')) {
                throw "Unexpected short guidance: $output"
            }
        } elseif (!$output.Contains("Owner''s tools\maid.exe' --upgrade-host")) {
            throw "Missing quoted command: $output"
        }
    }
  }
}
Write-Output 'PASS: installer host guidance (12 cases)'

$assetFunction = $tree.Find({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Get-ReleaseAsset'
}, $true)
. ([scriptblock]::Create($assetFunction.Extent.Text))

function Get-MaidReleaseMetadata($Uri, $Method) {
    if ($Uri -ceq "$base.atom") { return @{Content=$feedBody} }
    if ($Uri -ceq "$base/download/v$expected/MAID-$expected-windows-x64.sha256") {
        return @{Content=("a" * 64 + "  MAID-$expected-windows-x64.zip")}
    }
    throw "Unexpected metadata request: $Uri"
}

$base = 'https://github.com/cgy0071/MAID/releases'
$expected = '0.12.0-rc.20'
$entries = foreach ($v in @('0.12.0', '0.12.0-rc.9', $expected, '0.11.9-rc.99', '0.13.0-beta.1')) {
    "<entry><link href='$base/tag/v$v'/></entry>"
}
$feedXml = "<feed xmlns='http://www.w3.org/2005/Atom'>$($entries -join '')</feed>"
foreach ($bytes in @($false, $true)) {
    $feedBody = $feedXml
    if ($bytes) { $feedBody = [Text.Encoding]::UTF8.GetBytes(([char]0xfeff).ToString() + $feedXml) }
    $asset = Get-ReleaseAsset '' 'preview'
    if ($asset.Version -cne $expected -or $asset.Url -cne "$base/download/v$expected/MAID-$expected-windows-x64.zip") {
        throw 'Incorrect preview asset'
    }
}
$feedBody = "<feed><entry><link href='$base/tag/v0.12.0'/></entry></feed>"
try {
    Get-ReleaseAsset '' 'preview'
    throw 'Unexpected stable fallback'
} catch {
    if ($_.Exception.Message -notlike 'No preview release found.*') { throw }
}
Write-Output 'PASS: preview selection (text, bytes, no RC)'

# Exercise both bootstrap paths with a recording installer, never the real one.
& {
    $trial = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ("maid preview " + [guid]::NewGuid()))
    $entry = Join-Path $trial 'install-preview.ps1'
    $local = Join-Path $trial 'install.ps1'
    $probe = @'
[CmdletBinding()]
param($Channel,$Version,$InstallDir,$DataDir,[switch]$NoPath,[switch]$InstallSkill)
$record = @{}
foreach ($name in $PSBoundParameters.Keys) { $record[$name] = $PSBoundParameters[$name] }
[pscustomobject]$record
'@
    function Invoke-RestMethod($Uri) { $probe }
    try {
        Copy-Item -LiteralPath "$PSScriptRoot/../install-preview.ps1" -Destination $entry
        foreach ($useLocal in $false,$true) {
            if ($useLocal) { [IO.File]::WriteAllText($local,$probe) }
            $defaults = & $entry
            if ($defaults.Channel -ne 'preview' -or @($defaults.PSObject.Properties.Name).Count -ne 1) { throw 'Wrong preview defaults' }
            $options = @{InstallDir='custom root'; DataDir='custom data'; NoPath=$true; InstallSkill=$true}
            foreach ($pinned in $false,$true) {
                if ($pinned) { $options.Version = 'v0.12.0-rc.24' }
                $result = & $entry @options
                $names = @($result.PSObject.Properties.Name)
                foreach ($key in $options.Keys) {
                    if ($key -notin $names -or $result.$key -ne $options[$key]) { throw "Lost preview option $key" }
                }
                if ($pinned -and 'Channel' -in $names) { throw 'Conflicting preview channel' }
                if (!$pinned -and $result.Channel -ne 'preview') { throw 'Lost preview channel' }
            }
        }
    } finally {
        Remove-Item -LiteralPath $entry,$local -ErrorAction SilentlyContinue
        [IO.Directory]::Delete($trial.FullName)
    }
}
Write-Output 'PASS: preview bootstrap options (local and downloaded installer)'
