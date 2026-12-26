param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$Version = "0.5.2",
    [string]$OutputDir = ""
)

$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $RootDir "dist"
}
$OutputDir = [System.IO.Path]::GetFullPath($OutputDir)
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

$RustTarget = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }

Write-Host "Building ochetos-app and ochetos-cli for $RustTarget..."
Push-Location $RootDir
try {
    & cargo build --locked --release -p ochetos-app -p ochetos-cli --target $RustTarget
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed for $RustTarget" }
}
finally {
    Pop-Location
}

$ExePath = Join-Path $RootDir "target\$RustTarget\release\ochetos-app.exe"
if (-not (Test-Path $ExePath)) {
    throw "Missing compiled binary at $ExePath"
}
$CliExePath = Join-Path $RootDir "target\$RustTarget\release\ochetos.exe"
if (-not (Test-Path $CliExePath)) {
    throw "Missing compiled CLI binary at $CliExePath"
}

$IsccCommand = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
if ($IsccCommand) {
    $IsccPath = $IsccCommand.Source
}
else {
    $InnoRoots = @(${env:ProgramFiles(x86)}, $env:ProgramFiles) |
        Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
    $InnoDirs = foreach ($Root in $InnoRoots) {
        Get-ChildItem -LiteralPath $Root -Directory -Filter "Inno Setup *" -ErrorAction SilentlyContinue
    }
    $IsccCandidates = $InnoDirs |
        ForEach-Object { Join-Path $_.FullName "ISCC.exe" } |
        Where-Object { Test-Path $_ } |
        Sort-Object -Descending
    if (-not $IsccCandidates) {
        throw "Unable to locate ISCC.exe. Install Inno Setup and add it to PATH."
    }
    $IsccPath = $IsccCandidates[0]
}

function Find-WindowsSdkTool([string]$ToolName) {
    $Found = Get-Command $ToolName -ErrorAction SilentlyContinue
    if ($Found) { return $Found.Source }
    $SdkBinDir = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
    $Candidates = Get-ChildItem $SdkBinDir -Recurse -Filter $ToolName -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\x64\\" } |
        Sort-Object FullName -Descending
    if ($Candidates.Count -gt 0) { return $Candidates[0].FullName }
    throw "Unable to locate $ToolName in PATH or Windows 10/11 SDK."
}
$ManifestTool = Find-WindowsSdkTool "mt.exe"

$InstallerExe = Join-Path $OutputDir "ochetos-app-$Arch.exe"
Copy-Item $ExePath $InstallerExe -Force
& $ManifestTool -nologo -manifest (Join-Path $PSScriptRoot "ochetos.exe.manifest") "-outputresource:$InstallerExe;#1"
if ($LASTEXITCODE -ne 0) { throw "Failed to embed the Ochetos application manifest" }

$Arguments = @(
    "/DAppVersion=$Version",
    "/DAppArch=$Arch",
    "/DAppExe=$InstallerExe",
    "/DCliExe=$CliExePath",
    "/DCliShim=$(Join-Path $PSScriptRoot "ochetos.sh")",
    "/DSkillDir=$(Join-Path $RootDir "skills\ochetos")",
    "/DOutputDir=$OutputDir",
    (Join-Path $PSScriptRoot "installer.iss")
)
& $IsccPath @Arguments
if ($LASTEXITCODE -ne 0) { throw "Inno Setup compiler failed" }

Remove-Item -LiteralPath $InstallerExe -Force

$PackagePath = Join-Path $OutputDir "Ochetos-$Version-windows-$Arch-setup.exe"
$Hash = (Get-FileHash -Algorithm SHA256 $PackagePath).Hash.ToLowerInvariant()
Set-Content -Path "$PackagePath.sha256" -Value "$Hash  $(Split-Path -Leaf $PackagePath)" -Encoding Ascii
Write-Host "Packaged EXE installer: $PackagePath ($Hash)"
