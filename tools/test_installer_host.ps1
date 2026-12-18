# Exercise only the host guidance, without installing anything or contacting a host.
$ErrorActionPreference = 'Stop'
$tokens = $null
$errors = $null
$tree = [System.Management.Automation.Language.Parser]::ParseFile(
    (Resolve-Path "$PSScriptRoot/../install.ps1").Path, [ref]$tokens, [ref]$errors)
if ($errors) { throw $errors[0] }
$prepare = $tree.Find({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Prepare-MaidWorkspaceHost'
}, $true)
. ([scriptblock]::Create($prepare.Extent.Text))

function Invoke-MaidInstallerCommand($Executable, $Argument) {
    switch ($Argument) {
        '--help' { return @{ ExitCode=0; Output='--prepare-host-upgrade --upgrade-host' } }
        '--prepare-host-upgrade' { return @{ ExitCode=0; Output=$fixture } }
        default { throw "Unexpected operation: $Argument" }
    }
}

foreach ($NoPath in @($true, $false)) {
    foreach ($paused in @($true, $false)) {
        $fixture = "Kept this workspace's previous host."
        if ($paused) { $fixture += ' Upgrade target paused: previous plan' }
        $output = Prepare-MaidWorkspaceHost "C:\Owner's tools" 3>&1 6>&1 | Out-String
        $switch = $output -match '(?m)--upgrade-host\s*$'
        if ($switch -eq $paused) { throw "Unexpected switch guidance: $output" }
        if ($paused -and !$output.Contains("Owner''s tools\maid.exe' --upgrade-host --check")) {
            throw "Missing quoted preflight: $output"
        }
    }
}
Write-Output 'PASS: installer host guidance (4 cases)'
