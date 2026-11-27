# Explicitly downloads a portable compiler and packages the existing release executable.
# Does not install or launch TrayPilot, or modify system startup settings.
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$releaseExe = Join-Path $projectRoot 'target\release\traypilot.exe'
if (-not (Test-Path -LiteralPath $releaseExe)) {
    throw 'Build the release executable before packaging the installer.'
}

$versionMatch = Select-String -LiteralPath (Join-Path $projectRoot 'Cargo.toml') -Pattern '^version = "(\d+\.\d+\.\d+)"$'
if (-not $versionMatch) { throw 'Cargo.toml must contain a three-part release version.' }
$version = $versionMatch.Matches[0].Groups[1].Value

$toolsDirectory = Join-Path $projectRoot 'target\tools'
$compilerHome = Join-Path $toolsDirectory 'nsis-3.13'
$compiler = Join-Path $compilerHome 'Bin\makensis.exe'
if (-not (Test-Path -LiteralPath $compiler)) {
    $null = New-Item -ItemType Directory -Path $toolsDirectory -Force
    $archive = Join-Path $toolsDirectory 'nsis-3.13.zip'
    # SourceForge returns a download landing page for the PowerShell web cmdlet's
    # user agent. Use the same plain HTTP client verified by the download probe.
    $downloadClient = [System.Net.Http.HttpClient]::new()
    $downloadClient.Timeout = [TimeSpan]::FromSeconds(60)
    try {
        $archiveBytes = $downloadClient.GetByteArrayAsync('https://phoenixnap.dl.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip').GetAwaiter().GetResult()
        if ($archiveBytes.Length -lt 4 -or $archiveBytes[0] -ne 80 -or $archiveBytes[1] -ne 75) {
            throw 'Download returned a web page instead of the NSIS ZIP archive.'
        }
        [System.IO.File]::WriteAllBytes($archive, $archiveBytes)
    }
    finally {
        $downloadClient.Dispose()
    }
    # SHA-256 published on https://sourceforge.net/projects/nsis/files/NSIS%203/3.13/nsis-3.13.zip/download
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8') {
        throw 'Portable NSIS archive integrity check failed; extraction was not attempted.'
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $toolsDirectory -Force
}
if (-not (Test-Path -LiteralPath $compiler)) { throw "Compiler was not found at $compiler" }

$previousNsisDirectory = $env:NSISDIR
try {
    $env:NSISDIR = $compilerHome
    & $compiler /V2 "/DVERSION=$version" (Join-Path $projectRoot 'installer\TrayPilot.nsi')
    if ($LASTEXITCODE -ne 0) { throw "Installer compiler exited with code $LASTEXITCODE" }
}
finally {
    $env:NSISDIR = $previousNsisDirectory
}

$installer = Join-Path $projectRoot 'target\release\TrayPilot-setup.exe'
if (-not (Test-Path -LiteralPath $installer)) { throw 'Installer output was not created.' }
Write-Host "Installer created: $installer"
