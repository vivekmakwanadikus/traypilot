# Explicit publishing setup: creates/reuses a DPAPI-protected local signing seed,
# then configures the public key and private secret on the named GitHub repository.
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$')]
    [string]$Repository
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
Add-Type -AssemblyName System.Security.Cryptography.ProtectedData

$keyDirectory = Join-Path $env:LOCALAPPDATA 'TrayPilot-release'
$keyPath = Join-Path $keyDirectory ($Repository.Replace('/', '-') + '.dpapi')
$scope = [System.Security.Cryptography.DataProtectionScope]::CurrentUser
$seed = $null
$previousSigningSeed = $env:UPDATE_SIGNING_KEY
try {
    if (Test-Path -LiteralPath $keyPath) {
        $seed = [System.Security.Cryptography.ProtectedData]::Unprotect([System.IO.File]::ReadAllBytes($keyPath), $null, $scope)
    } else {
        $seed = [byte[]]::new(32)
        [System.Security.Cryptography.RandomNumberGenerator]::Fill($seed)
        $encryptedSeed = [System.Security.Cryptography.ProtectedData]::Protect($seed, $null, $scope)
        $null = New-Item -ItemType Directory -Path $keyDirectory -Force
        [System.IO.File]::WriteAllBytes($keyPath, $encryptedSeed)
    }
    if ($seed.Length -ne 32) { throw 'Stored signing seed has the wrong length.' }
    $env:UPDATE_SIGNING_KEY = [Convert]::ToBase64String($seed)
    $publicKeyOutput = & cargo run --manifest-path (Join-Path $projectRoot 'Cargo.toml') --locked --release --bin release-manifest -- --public-key
    if ($LASTEXITCODE -ne 0) { throw 'Could not derive the public update verification key.' }
    $publicKey = ($publicKeyOutput -join '').Trim()
    if ([Convert]::FromBase64String($publicKey).Length -ne 32) { throw 'Derived public key has the wrong length.' }

    # gh reads the private seed from stdin: it never appears as a command argument.
    $env:UPDATE_SIGNING_KEY | & gh secret set UPDATE_SIGNING_KEY --repo $Repository
    if ($LASTEXITCODE -ne 0) { throw 'GitHub signing secret setup failed.' }
    & gh variable set UPDATE_PUBLIC_KEY --repo $Repository --body $publicKey
    if ($LASTEXITCODE -ne 0) { throw 'GitHub verification key setup failed.' }
    Write-Host "Release signing configured for $Repository."
    Write-Host "Windows-protected local backup: $keyPath"
}
finally {
    $env:UPDATE_SIGNING_KEY = $previousSigningSeed
    if ($null -ne $seed) { [Array]::Clear($seed, 0, $seed.Length) }
}
