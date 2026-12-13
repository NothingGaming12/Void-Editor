# The pinned Inno Setup compiler for scripts/package-windows.ps1 -Installer.
#
# Dot-source it, then call Get-InnoSetup <tools folder>: it returns the path of
# ISCC.exe. The order is INNO_SETUP_DIR (a folder holding ISCC.exe), then the
# copy in the tools folder, else the official installer is downloaded from the
# issrc GitHub release, checked against the SHA-256 below and unpacked with
# /PORTABLE=1: no admin rights, nothing in the registry, no shortcuts, no
# uninstall entry. Delete the folder to remove it.
#
# void-editor.iss refuses any other version (package-windows.ps1 passes it on as
# /DInnoVersion). To move to another, change all three values together; the hash is the
# one winget publishes: winget show --id JRSoftware.InnoSetup

$InnoVersion = '6.7.3'
$InnoUrl = 'https://github.com/jrsoftware/issrc/releases/download/is-6_7_3/innosetup-6.7.3.exe'
$InnoSha256 = '9c73c3bae7ed48d44112a0f48e66742c00090bdb5bef71d9d3c056c66e97b732'

function Get-InnoSetup([string]$toolsDir) {
    if ($env:INNO_SETUP_DIR) {
        $iscc = Join-Path $env:INNO_SETUP_DIR 'ISCC.exe'
        if (-not (Test-Path $iscc)) { throw "INNO_SETUP_DIR is set but $iscc does not exist" }
    } else {
        $dir = Join-Path $toolsDir "innosetup-$InnoVersion"
        $iscc = Join-Path $dir 'ISCC.exe'
        if (-not (Test-Path $iscc)) {
            New-Item -ItemType Directory -Force $toolsDir | Out-Null
            $setup = Join-Path $toolsDir "innosetup-$InnoVersion.exe"
            Write-Host "Fetching Inno Setup $InnoVersion"
            Invoke-WebRequest -Uri $InnoUrl -OutFile $setup -UseBasicParsing
            $hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($hash -ne $InnoSha256) {
                Remove-Item -Force $setup
                throw "Inno Setup hash mismatch: got $hash, expected $InnoSha256"
            }
            $p = Start-Process -FilePath $setup -PassThru -Wait -ArgumentList @(
                '/PORTABLE=1', '/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/DIR=`"$dir`"")
            if ($p.ExitCode -ne 0 -or -not (Test-Path $iscc)) { throw "Inno Setup did not unpack (exit $($p.ExitCode))" }
            Remove-Item -Force $setup
        }
    }
    return $iscc
}
