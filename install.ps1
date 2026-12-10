[CmdletBinding()]
param(
    [string]$Version,
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'MAID\workbench'),
    [string]$DataDir,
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
            if ($name -cnotin @('maid.exe', 'LICENSE', 'START-HERE.md', 'START-HERE.zh-CN.md') -and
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

# Old and portable builds may use a different pipe even for the same project.
function Show-MaidHostInventory([string]$Destination, [string]$Index) {
    try {
        $hosts = @(Get-CimInstance Win32_Process -Filter "Name='maid.exe'" -ErrorAction Stop |
            Where-Object { $_.CommandLine -match '(?:^|\s)--native-host(?:\s|$)' -and $_.ExecutablePath -and
                $_.ExecutablePath -ine (Join-Path $Destination 'maid.exe') })
        if ($hosts.Count -eq 0) { return }
        Write-Warning "Found $($hosts.Count) background MAID host(s) running from other builds or installations. Their live clients can still hold conversation locks after the frontend closes."
        $stateRoot = Join-Path (Split-Path -Parent $Index) 'native-workbench-state'
        $states = @($hosts | ForEach-Object {
            if ($_.CommandLine -match '\s--native-host\s+(?:"([^"]+)"|([^"]+?))\s*$') {
                $state = ($Matches[1] + $Matches[2]).Trim()
                if ([IO.Path]::IsPathRooted($state) -and
                    [IO.Path]::GetDirectoryName($state) -ieq $stateRoot -and
                    [IO.Path]::GetFileName($state) -match '^host-[0-9a-f]{16}$') { $state }
            }
        } | Sort-Object -Unique)
        # The installer may be used to reinstall or roll back an older release.
        $candidateExe = Join-Path $Destination 'maid.exe'
        $canRetire = $states.Count -gt 0 -and ((& $candidateExe --help) -match '--retire-idle-host')
        foreach ($state in $states) {
            if (-not $canRetire) { break }
            & (Join-Path $Destination 'maid.exe') --retire-idle-host $state
            if ($LASTEXITCODE) { Write-Warning 'An older host could not be retired automatically.' }
        }
        foreach ($group in ($hosts | Group-Object ExecutablePath)) {
            Write-Host ("  {0}  (host PID: {1})" -f $group.Name, ($group.Group.ProcessId -join ', '))
        }
        Write-Host 'Finish pending work and close the affected conversation in its original MAID workbench. Then press R in Resume / Link in the updated workbench.'
    } catch {
        Write-Warning 'Could not inspect background MAID hosts. If a chat is locked, check the original MAID workbench.'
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
    $previousCommand = Get-Command maid -ErrorAction SilentlyContinue
    [void][IO.Directory]::CreateDirectory($root)
    $lockPath = Join-Path $root 'install.lock'
    try {
        $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None')
    } catch [IO.IOException] {
        throw "Cannot lock $root. Check whether another MAID installation is in progress."
    }
    $staging = Join-Path $root ('.install-' + [Guid]::NewGuid().ToString('N'))
    try {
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
        $reported = & $candidate --version
        if ($LASTEXITCODE -ne 0 -or ($reported -join "`n") -cne "MAID $number") {
            throw 'Downloaded executable did not report the expected MAID version.'
        }
        Write-TextFile (Join-Path $unpacked 'maid-install.json') (@{ index = $index } | ConvertTo-Json -Compress)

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

        Show-MaidHostInventory $destination $index
        Write-Host "Installed MAID $number."
        Write-Host "Launcher: $launcher"
        Write-Host "Project index: $index"
        if (-not $NoPath) { Write-Host 'Open a new terminal, run maid --version, then run maid.' }
        if ($null -ne $previousCommand -and $previousCommand.Source -ine $launcher) {
            Write-Warning 'Another maid command was found before installation. If a new terminal still starts it, run where.exe maid and Get-Command maid -All to find the earlier entry.'
        }
    } finally {
        $lock.Dispose()
        if (Test-Path -LiteralPath $staging -PathType Container) {
            $item = Get-Item -LiteralPath $staging -Force
            if ($item.Parent.FullName -ieq $root -and -not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                Remove-Item -LiteralPath $item.FullName -Recurse -Force
            }
        }
    }
}

Install-MaidRelease
