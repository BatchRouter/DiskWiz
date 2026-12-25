[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string] $Tag
)

$ErrorActionPreference = 'Stop'
if ($Tag -cnotmatch '\Av[0-9]+\.[0-9]+\.[0-9]+\z') {
    throw 'Usage: .\install.ps1 vMAJOR.MINOR.PATCH'
}
$target = switch ($env:PROCESSOR_ARCHITECTURE) {
    'AMD64' { 'x86_64-pc-windows-msvc' }
    'ARM64' { 'aarch64-pc-windows-msvc' }
}
if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITEW6432 -or !$target) {
    throw 'DiskWiz requires 64-bit PowerShell on Windows for this installer.'
}

$version = $Tag.Substring(1)
$archive = "diskwiz-$version-$target.zip"
$release = "https://github.com/BatchRouter/DiskWiz/releases/download/$Tag"
$directory = Join-Path $env:LOCALAPPDATA 'DiskWiz'
$destination = Join-Path $directory 'diskwiz.exe'
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('diskwiz-install-' + [Guid]::NewGuid().ToString('N'))
$staged = Join-Path $directory ('.diskwiz-' + [Guid]::NewGuid().ToString('N'))
$commands = @('diskwiz', 'dwz')
$preserveStage = $false

function Receive-ReleaseFile([string] $Url, [string] $Path) {
    curl.exe -q --proto '=https' --proto-redir '=https' --fail --silent --show-error `
        --location --retry 3 --output $Path $Url
    if ($LASTEXITCODE -ne 0) {
        throw "Could not download $Url"
    }
}

function Get-ArchiveDigest([string] $Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $sha256 = [Security.Cryptography.SHA256]::Create()
        try {
            [BitConverter]::ToString($sha256.ComputeHash($stream)).Replace('-', '')
        } finally {
            $sha256.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}

New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    $checksums = Join-Path $scratch 'SHA256SUMS'
    Receive-ReleaseFile "$release/SHA256SUMS" $checksums
    $name = [regex]::Escape($archive)
    $records = @(Select-String -CaseSensitive -LiteralPath $checksums -Pattern "[ \t]+$name\z")
    if ($records.Count -ne 1 -or $records[0].Line -cnotmatch "\A([0-9a-f]{64})[ \t]+$name\z") {
        throw "Invalid or missing checksum for $archive."
    }
    $digest = $Matches[1]
    $download = Join-Path $scratch $archive
    Receive-ReleaseFile "$release/$archive" $download
    if ((Get-ArchiveDigest $download) -ne $digest) {
        throw "Checksum mismatch for $archive."
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($download, $scratch)
    foreach ($command in $commands) {
        $binary = Join-Path $scratch "$command.exe"
        $reported = & $binary --version
        if ($LASTEXITCODE -ne 0 -or $reported -cne "$command $version") {
            throw "The downloaded executable did not report $command $version."
        }
        if (Test-Path -LiteralPath (Join-Path $directory "$command.exe") -PathType Container) {
            throw "The installation destination for $command is a directory."
        }
    }
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    New-Item -ItemType Directory -Path $staged | Out-Null
    foreach ($command in $commands) {
        Copy-Item -LiteralPath (Join-Path $scratch "$command.exe") -Destination $staged
    }
    $installed = @()
    try {
        foreach ($command in $commands) {
            $source = Join-Path $staged "$command.exe"
            $target = Join-Path $directory "$command.exe"
            if ([IO.File]::Exists($target)) {
                [IO.File]::Replace($source, $target, (Join-Path $staged "$command.previous"))
            } else {
                [IO.File]::Move($source, $target)
            }
            $installed += $command
        }
    } catch {
        try {
            foreach ($command in $installed) {
                $target = Join-Path $directory "$command.exe"
                $previous = Join-Path $staged "$command.previous"
                if ([IO.File]::Exists($previous)) {
                    [IO.File]::Replace($previous, $target, [NullString]::Value)
                } else {
                    [IO.File]::Delete($target)
                }
            }
        } catch {
            $preserveStage = $true
            throw "Could not roll back the DiskWiz upgrade. Recoverable files are in $staged. $_"
        }
        throw
    }
    $startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    New-Item -ItemType Directory -Path $startMenu -Force | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path $startMenu 'DiskWiz.lnk'))
    $shortcut.TargetPath = $destination
    $shortcut.Arguments = 'desktop'
    $shortcut.WorkingDirectory = $directory
    $shortcut.Description = 'Open DiskWiz'
    $shortcut.Save()
    foreach ($command in $commands) {
        $installedPath = Join-Path $directory "$command.exe"
        Write-Output "Installed $installedPath"
    }
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
    if (!$preserveStage -and (Test-Path -LiteralPath $staged)) {
        Remove-Item -LiteralPath $staged -Recurse -Force
    }
}
