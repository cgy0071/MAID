[CmdletBinding()]
param(
    [string]$Version,
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'MAID\workbench'),
    [string]$DataDir,
    [switch]$InstallSkill,
    [switch]$NoPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Write-TextFile([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false))
}

function Get-MaidVersion([string]$Path) {
    $value = (Get-Content -LiteralPath $Path -Raw).Trim()
    if ($value -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid MAID version pointer.' }
    return $value
}

function Add-MaidToUserPath([string]$Bin) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try {
        $raw = $key.GetValue('Path', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $kind = if ($null -eq $raw) { [Microsoft.Win32.RegistryValueKind]::ExpandString } else { $key.GetValueKind('Path') }
        if ($kind -notin @('String', 'ExpandString')) { throw 'User PATH is not a string.' }
        $rest = @(([string]$raw -split ';') | Where-Object {
            $_ -and [Environment]::ExpandEnvironmentVariables($_.Trim().Trim('"')).TrimEnd('\', '/') -ine $Bin
        })
        $next = (@($Bin) + $rest) -join ';'
        if ($next -ceq $raw) { return }
        $key.SetValue('Path', $next, $kind)
    } finally {
        $key.Dispose()
    }
    if (-not ('MaidInstaller.EnvironmentUpdate' -as [type])) {
        Add-Type -Namespace MaidInstaller -Name EnvironmentUpdate -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern System.IntPtr SendMessageTimeout(System.IntPtr window, uint message,
    System.UIntPtr parameter, string change, uint flags, uint timeout, out System.UIntPtr result);
'@
    }
    $result = [UIntPtr]::Zero
    [void][MaidInstaller.EnvironmentUpdate]::SendMessageTimeout(
        [IntPtr]0xffff, 0x1a, [UIntPtr]::Zero, 'Environment', 2, 1000, [ref]$result)
}

function Get-ReleaseAsset([string]$Tag) {
    $releaseRoot = 'https://github.com/cgy0071/MAID/releases'
    if (-not $Tag) {
        # GitHub redirects this public URL to the latest stable release tag.
        $response = Invoke-WebRequest -UseBasicParsing -Uri "$releaseRoot/latest" -Method Head -TimeoutSec 30
        $resolvedUri = if ($PSVersionTable.PSEdition -eq 'Desktop') {
            $response.BaseResponse.ResponseUri.AbsoluteUri
        } else {
            $response.BaseResponse.RequestMessage.RequestUri.AbsoluteUri
        }
        if ($resolvedUri -notmatch ('^' + [regex]::Escape("$releaseRoot/tag/") + '(v\d+\.\d+\.\d+)$')) {
            throw 'Could not resolve the latest stable MAID release. Try the installer with -Version vX.Y.Z.'
        }
        $Tag = $Matches[1]
    }
    if ($Tag -notmatch '^v(\d+\.\d+\.\d+)$') {
        throw 'Expected a stable MAID release with a numeric version.'
    }

    $number = $Matches[1]
    $name = "MAID-$number-windows-x64.zip"
    $assetRoot = "$releaseRoot/download/$Tag"
    $response = Invoke-WebRequest -UseBasicParsing -Uri "$assetRoot/MAID-$number-windows-x64.sha256" -TimeoutSec 30
    $checksum = if ($response.Content -is [byte[]]) {
        [Text.Encoding]::ASCII.GetString($response.Content)
    } else {
        [string]$response.Content
    }
    if ($checksum.Trim() -cnotmatch ('^([a-fA-F0-9]{64})[ \t]+\*?' + [regex]::Escape($name) + '$')) {
        throw "Release $Tag is missing a valid SHA-256 checksum for $name."
    }
    return @{ Version = $number; Url = "$assetRoot/$name"; Sha256 = $Matches[1] }
}

function Expand-MaidPackage([string]$Archive, [string]$Destination) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($Archive)
    try {
        foreach ($entry in $zip.Entries) {
            $name = $entry.FullName
            if ($name -cnotin @('maid.exe', 'LICENSE', 'START-HERE.md', 'START-HERE.zh-CN.md', 'secretary-guide.en.md', 'secretary-guide.zh-CN.md', 'skills/maid-workbench/SKILL.md', 'skills/maid-workbench/agents/openai.yaml') -and
                $name -cnotmatch '^licenses/[A-Za-z0-9][A-Za-z0-9_.+\-]*/[A-Za-z0-9][A-Za-z0-9_.+ -]*$') {
                throw "Unexpected path in the MAID release package: $name"
            }
        }
    } finally {
        $zip.Dispose()
    }
    [IO.Compression.ZipFile]::ExtractToDirectory($Archive, $Destination)
    foreach ($name in @('maid.exe', 'LICENSE', 'START-HERE.md', 'START-HERE.zh-CN.md')) {
        if (-not (Test-Path -LiteralPath (Join-Path $Destination $name) -PathType Leaf)) {
            throw "The MAID release package is missing $name."
        }
    }
}

function Invoke-MaidInstallerCommand([string]$Executable, [string]$Argument) {
    $start = [Diagnostics.ProcessStartInfo]::new($Executable, $Argument)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    $process = [Diagnostics.Process]::Start($start)
    try {
        $output = $process.StandardOutput.ReadToEnd()
        $process.WaitForExit()
        return @{ ExitCode = $process.ExitCode; Output = $output }
    } finally {
        $process.Dispose()
    }
}

function Prepare-MaidWorkspaceHost([string]$Destination) {
    try {
        $candidateExe = Join-Path $Destination 'maid.exe'
        # Reinstalling or rolling back an older release must not probe or
        # retire hosts for other indexes, including siblings in one data folder.
        $help = Invoke-MaidInstallerCommand $candidateExe '--help'
        if ($help.ExitCode -eq 0 -and $help.Output -match '--prepare-host-upgrade') {
            $check = Invoke-MaidInstallerCommand $candidateExe '--prepare-host-upgrade'
            if ($check.Output.Trim()) { Write-Host $check.Output.TrimEnd() }
            if ($check.ExitCode) { Write-Warning 'The host for this workspace could not be checked. Open MAID to inspect it.' }
            elseif ($check.Output -match 'Kept this workspace.s previous host') {
                Write-Warning 'Host update pending. Closing the workbench leaves clients running.'
                if ($help.Output -match '--upgrade-host ') {
                    Write-Host 'Save drafts, finish tasks and release typing (Ctrl+]). In a new PowerShell outside MAID, run'
                    Write-Host ('   & ''' + $candidateExe.Replace("'", "''") + ''' --upgrade-host')
                    Write-Host 'Add --check for a read-only preview. If blocked, review the listed windows.'
                    Write-Host 'After switching, open MAID and verify saved chats. Manual steps if needed:'
                }
                Write-Host '1. Save drafts and Shell work. Release typing with Ctrl+]. Check tasks (Alt+J) and replies (Alt+I).'
                Write-Host '2. After work finishes, save history and exit remaining clients from inside each one. Avoid Close, which removes the window.'
                Write-Host '3. Quit old workbenches. In a new PowerShell outside MAID, run:'
                Write-Host ('   & ''' + $candidateExe.Replace("'", "''") + ''' --prepare-host-upgrade')
                Write-Host '4. If Kept persists, check remaining work. Otherwise reopen MAID and verify Host: compatible with --diagnose.'
                Write-Host 'English / Chinese guide: https://github.com/cgy0071/MAID#switching-the-background-host'
            }
            elseif (-not $check.Output.Trim()) {
                # Older installers received empty output for both a matching host and no host.
                $diagnosis = Invoke-MaidInstallerCommand $candidateExe '--diagnose'
                if ($diagnosis.ExitCode -eq 0 -and $diagnosis.Output -match '(?m)^Host: compatible \| (\d+) live\s*$') {
                    Write-Host "Background host compatible ($($Matches[1]) live). No restart needed, even if the running version differs."
                } else {
                    Write-Host 'No compatible host confirmed. Open MAID, then run maid --diagnose to check the host.'
                }
            }
        }
    } catch {
        Write-Warning 'The host for this workspace could not be checked. Open MAID to inspect it.'
    }
}

function Install-MaidRelease {
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
        [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
        throw 'This installer requires Windows x64.'
    }
    if ($Version -and $Version -notmatch '^v\d+\.\d+\.\d+$') { throw 'Use a stable tag such as v0.4.2.' }
    $root = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallDir).TrimEnd('\', '/')
    if ($root -match '^[A-Za-z]:$|[%;]' -or $root -notmatch '^[A-Za-z]:\\') {
        throw 'Use a local installation folder below a drive root, without percent signs or semicolons.'
    }
    $bin = Join-Path $root 'bin'
    $releases = Join-Path $root 'releases'
    $pointer = Join-Path $root 'current.txt'
    $launcher = Join-Path $bin 'maid.cmd'
    $previousCommands = @(Get-Command maid -All -ErrorAction SilentlyContinue)
    [void][IO.Directory]::CreateDirectory($root)
    $lockPath = Join-Path $root 'install.lock'
    try {
        $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None')
    } catch [IO.IOException] {
        throw "Cannot lock $root. Check whether another MAID installation is in progress."
    }
    $staging = Join-Path $root ('.install-' + [Guid]::NewGuid().ToString('N'))
    try {
        $settings = $null
        $index = if ($DataDir) {
            Join-Path $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($DataDir) 'projects.json'
        } else {
            Join-Path $root 'maid-data\projects.json'
        }
        if (Test-Path -LiteralPath $pointer -PathType Leaf) {
            $previous = Get-MaidVersion $pointer
            $settingsPath = Join-Path $releases "$previous\maid-install.json"
            $settings = Get-Content -LiteralPath $settingsPath -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($DataDir -and $index -ine $settings.index) {
                throw "This installation already uses $($settings.index). Use the same data folder when upgrading."
            }
            $index = $settings.index
        }

        $package = Get-ReleaseAsset $Version
        $number = $package.Version
        Write-Host "Downloading MAID $number for Windows x64..."
        [void][IO.Directory]::CreateDirectory($staging)
        $archive = Join-Path $staging 'maid.zip'
        for ($attempt = 1; $attempt -le 3; $attempt++) {
            try {
                Invoke-WebRequest -UseBasicParsing -Uri $package.Url -OutFile $archive -TimeoutSec 90
                if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $package.Sha256) {
                    throw 'MAID download failed SHA-256 verification.'
                }
                break
            } catch {
                if ($attempt -eq 3) { throw }
                Write-Warning "Download attempt $attempt failed. Retrying."
                Start-Sleep -Seconds $attempt
            }
        }
        $unpacked = Join-Path $staging 'package'
        Expand-MaidPackage $archive $unpacked
        $candidate = Join-Path $unpacked 'maid.exe'
        $reported = Invoke-MaidInstallerCommand $candidate '--version'
        if ($reported.ExitCode -ne 0 -or $reported.Output.TrimEnd() -cne "MAID $number") {
            throw 'Downloaded executable did not report the expected MAID version.'
        }
        $nextSettings = [ordered]@{ index = $index }
        if ($null -ne $settings) {
            foreach ($field in @('config', 'python', 'cli', 'external')) {
                $property = $settings.PSObject.Properties[$field]
                if ($null -ne $property) { $nextSettings[$field] = $property.Value }
            }
        }
        Write-TextFile (Join-Path $unpacked 'maid-install.json') ($nextSettings | ConvertTo-Json -Depth 8 -Compress)

        [void][IO.Directory]::CreateDirectory($releases)
        [void][IO.Directory]::CreateDirectory($bin)
        $destination = Join-Path $releases $number
        if (Test-Path -LiteralPath $destination) {
            $existing = Get-Content -LiteralPath (Join-Path $destination 'maid-install.json') -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($existing.index -ine $index -or
                (Get-FileHash -LiteralPath (Join-Path $destination 'maid.exe')).Hash -ne (Get-FileHash -LiteralPath $candidate).Hash) {
                throw "The installed v$number files differ from the validated release or data path. Keeping the current installation."
            }
        } else {
            [IO.Directory]::Move($unpacked, $destination)
        }
        # Keep this launcher stable so existing terminals use the new pointer too.
        if (-not (Test-Path -LiteralPath $launcher -PathType Leaf)) {
            $batch = @'
@echo off
setlocal DisableDelayedExpansion
set "MAID_VERSION="
set /p "MAID_VERSION=" < "%~dp0..\current.txt"
if not defined MAID_VERSION (
    echo MAID has no active release. Run the MAID installer again. 1>&2
    exit /b 1
)
"%~dp0..\releases\%MAID_VERSION%\maid.exe" %*
exit /b %errorlevel%
'@
            $newLauncher = Join-Path $staging 'maid.cmd'
            Write-TextFile $newLauncher (($batch -replace '\r?\n', "`r`n") + "`r`n")
            [IO.File]::Move($newLauncher, $launcher)
        }
        $newPointer = Join-Path $staging 'current.txt'
        Write-TextFile $newPointer "$number`r`n"
        if (Test-Path -LiteralPath $pointer -PathType Leaf) {
            [IO.File]::Replace($newPointer, $pointer, (Join-Path $staging 'previous.txt'))
        } else {
            [IO.File]::Move($newPointer, $pointer)
        }
        if (-not $NoPath) { Add-MaidToUserPath $bin }

        if ($InstallSkill) {
            $skillSource = Join-Path $destination 'skills\maid-workbench'
            $skillsRoot = Join-Path $env:USERPROFILE '.agents\skills'
            $skillTarget = Join-Path $skillsRoot 'maid-workbench'
            if (Test-Path -LiteralPath $skillTarget) {
                Write-Warning "Existing skill preserved at $skillTarget"
            } elseif (Test-Path -LiteralPath (Join-Path $skillSource 'SKILL.md')) {
                [void][IO.Directory]::CreateDirectory($skillsRoot)
                Copy-Item -LiteralPath $skillSource -Destination $skillTarget -Recurse
                Write-Host "Installed MAID skill at $skillTarget"
            } else { Write-Warning 'This release has no bundled skill.' }
        }
        Prepare-MaidWorkspaceHost $destination
        Write-Host "Installed MAID $number."
        Write-Host "Launcher: $launcher"
        Write-Host "Project index: $index"
        if (-not $NoPath) { Write-Host 'Open a new terminal, run maid --version, then run maid.' }
        foreach ($previousCommand in $previousCommands) {
            if ($previousCommand.Source -ieq $launcher) { continue }
            Write-Host "Other command: $($previousCommand.Source) ($($previousCommand.CommandType))"
            Write-Warning 'Another maid command was found before installation. If a new terminal still starts it, run maid --diagnose and Get-Command maid -All to find the earlier entry.'
        }
    } finally {
        $lock.Dispose()
        if (Test-Path -LiteralPath $staging -PathType Container) {
            $item = Get-Item -LiteralPath $staging -Force
            if ($item.Parent.FullName -ieq $root -and -not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                try {
                    Remove-Item -LiteralPath $item.FullName -Recurse -Force
                } catch {
                    Write-Warning "Could not remove installer staging directory: $($item.FullName)"
                }
            }
        }
    }
}

Install-MaidRelease
