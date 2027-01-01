# Build the Windows programs, the portable .zip, and the Inno Setup installer for one architecture.
# The files go to dist\release. Each file gets a .sha256 file.
#
# Usage: packaging\windows\package.ps1 -Arch x86_64
param(
    [Parameter(Mandatory)]
    [ValidateSet("x86_64", "aarch64", "i686")]
    [string]$Arch
)

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
$target = "$Arch-pc-windows-msvc"
$binDir = "target\$target\release"
$outDir = "dist\release"
$programs = "argbfy.exe", "argbfy-gui.exe"

cargo build --locked --release --workspace --target $target
if ($LASTEXITCODE -ne 0) { throw "cargo build failed." }

foreach ($program in $programs) {
    $path = Join-Path (Get-Location) "$binDir\$program"
    # A clean Windows does not have the Visual C++ runtime DLLs.
    $text = [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($path))
    if ($text -match '(?i)(vcruntime|msvcp)\d+\w*\.dll') { throw "$program needs $($Matches[0])." }
    $fileVersion = (Get-Item $path).VersionInfo.FileVersion
    if ($fileVersion -ne $version) { throw "$program has file version '$fileVersion', not '$version'." }
}

$stageDir = "$outDir\stage-windows-$Arch"
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
foreach ($program in $programs) { Copy-Item "$binDir\$program" $stageDir }
Copy-Item README.md, LICENSE, assets\fonts\LICENSE-DejaVu.txt $stageDir
Compress-Archive -Path "$stageDir\*" -DestinationPath "$outDir\argbfy-windows-$Arch.zip" -Force
Remove-Item -Recurse -Force $stageDir

# Inno Setup can be installed for all users or for one user.
$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
$userIscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
if (-not (Test-Path $iscc) -and (Test-Path $userIscc)) { $iscc = $userIscc }
if (-not (Test-Path $iscc)) {
    choco install innosetup --version 6.7.1 -y --no-progress
    if ($LASTEXITCODE -ne 0) { throw "The Inno Setup installation failed." }
}
& $iscc "/DAppVersion=$version" "/DAppArch=$Arch" "/DBinDir=..\..\$binDir" packaging\windows\argbfy.iss
if ($LASTEXITCODE -ne 0) { throw "The Inno Setup compiler failed." }

foreach ($file in "argbfy-windows-$Arch.zip", "argbfy-$version-windows-$Arch-setup.exe") {
    $hash = (Get-FileHash "$outDir\$file" -Algorithm SHA256).Hash.ToLower()
    "$hash  $file" | Out-File -Encoding ascii -NoNewline "$outDir\$file.sha256"
}
