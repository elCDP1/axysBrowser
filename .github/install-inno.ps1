# Installs the pinned Inno Setup compiler for the current user only.
#
# Official download (jrsoftware.org -> GitHub release is-7_1_1):
#   https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe
# SHA-256 (verified against the downloaded file on 2026-12-22):
#   8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0
# Authenticode signer: CN=Pyrsys B.V. (issued by Sectigo Public Code Signing CA R36).
# License: Inno Setup License (free to use; commercial users are asked to buy a
# license). The script refuses to run unless both the SHA-256 and the
# Authenticode signature are valid and belong to the expected publisher.
#
# Usage: pwsh -NoProfile -File .github/install-inno.ps1 [-InstallDir <dir>]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 7')
)

$ErrorActionPreference = 'Stop'

$version = '7.1.1'
$url = 'https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe'
$expectedSha = '8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0'
$expectedSubject = 'CN=Pyrsys B.V.'

$iscc = Join-Path $InstallDir 'ISCC.exe'
if (Test-Path $iscc) {
    Write-Output "Inno Setup $version already installed: $iscc"
    Write-Output "ISCC=$iscc"
    if ($env:GITHUB_PATH) { $InstallDir | Out-File -FilePath $env:GITHUB_PATH -Append -Encoding utf8 }
    exit 0
}

$download = Join-Path $env:TEMP "innosetup-$version-x64.exe"
if (-not (Test-Path $download)) {
    Write-Output "Downloading Inno Setup $version from the official GitHub release"
    Invoke-WebRequest -Uri $url -OutFile $download -UseBasicParsing
}

$actualSha = (Get-FileHash -Algorithm SHA256 -Path $download).Hash.ToLowerInvariant()
if ($actualSha -ne $expectedSha) {
    Remove-Item -Force $download -ErrorAction SilentlyContinue
    throw "Inno Setup SHA-256 mismatch: expected $expectedSha, got $actualSha"
}

$signature = Get-AuthenticodeSignature -FilePath $download
if ($signature.Status -ne 'Valid') {
    throw "Inno Setup Authenticode signature is not valid: $($signature.Status)"
}
if (-not $signature.SignerCertificate -or $signature.SignerCertificate.Subject -notlike "*$expectedSubject*") {
    throw "Inno Setup signer is not the expected publisher ($expectedSubject): $($signature.SignerCertificate.Subject)"
}

Write-Output "Verified SHA-256 $actualSha and signature by $($signature.SignerCertificate.Subject)"

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$log = Join-Path $env:TEMP "innosetup-$version-install.log"
# Start-Process joins an argument array with spaces without quoting entries,
# so the install directory (which contains a space) needs explicit quotes.
$installerArgs = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /DIR=`"$InstallDir`" /LOG=`"$log`""
$proc = Start-Process -FilePath $download -ArgumentList $installerArgs -PassThru -Wait
if ($proc.ExitCode -ne 0) {
    throw "Inno Setup installer exited with code $($proc.ExitCode); see $log"
}
$deadline = (Get-Date).AddSeconds(30)
while (-not (Test-Path $iscc) -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 500
}
if (-not (Test-Path $iscc)) {
    throw "Inno Setup did not install ISCC.exe at $iscc"
}

$reported = (& $iscc --version 2>$null | Select-Object -First 1)
Write-Output "Installed Inno Setup $version ($reported): $iscc"
Write-Output "ISCC=$iscc"
if ($env:GITHUB_PATH) { $InstallDir | Out-File -FilePath $env:GITHUB_PATH -Append -Encoding utf8 }
if ($env:GITHUB_ENV) { "INNO_SETUP_ISCC=$iscc" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8 }
