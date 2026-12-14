param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$Version = "0.3.0",
    [string]$Publisher = "CN=Tekmor",
    [string]$PfxPath = "",
    [string]$PfxPassword = "",
    [string]$OutputDir = ""
)

$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $RootDir "dist"
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

$RustTarget = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }

$Parts = $Version.Split(".")
$MsixVersion = if ($Parts.Length -eq 3) { "$Version.0" } else { $Version }

Write-Host "Building tekmor-app for $RustTarget..."
Push-Location $RootDir
try {
    & cargo build --locked --release -p tekmor-app --target $RustTarget
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed for $RustTarget" }
}
finally {
    Pop-Location
}

$ExePath = Join-Path $RootDir "target\$RustTarget\release\tekmor-app.exe"
if (-not (Test-Path $ExePath)) {
    throw "Missing compiled binary at $ExePath"
}

$StageDir = Join-Path $OutputDir "msix-stage-$Arch"
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
$AssetsDir = Join-Path $StageDir "assets"
New-Item -ItemType Directory -Force -Path $AssetsDir | Out-Null

$StagedExe = Join-Path $StageDir "tekmor-app.exe"
Copy-Item $ExePath $StagedExe
Copy-Item (Join-Path $RootDir "assets\icons\msix\*.png") $AssetsDir

$ManifestTemplate = Get-Content (Join-Path $PSScriptRoot "AppxManifest.xml.in") -Raw
$ManifestXml = $ManifestTemplate.Replace("@VERSION@", $MsixVersion).Replace("@ARCH@", $Arch).Replace("@PUBLISHER@", $Publisher)
Set-Content -Path (Join-Path $StageDir "AppxManifest.xml") -Value $ManifestXml -Encoding UTF8

function Find-WindowsSdkTool([string]$ToolName) {
    $Found = Get-Command $ToolName -ErrorAction SilentlyContinue
    if ($Found) { return $Found.Source }
    $Candidates = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter $ToolName -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\x64\\" } |
        Sort-Object FullName -Descending
    if ($Candidates.Count -gt 0) { return $Candidates[0].FullName }
    throw "Unable to locate $ToolName in PATH or Windows 10/11 SDK."
}

$MakeAppx = Find-WindowsSdkTool "makeappx.exe"
$SignTool = Find-WindowsSdkTool "signtool.exe"

# Replace GPUI's manifest only in the staged executable, before packing and signing.
$ManifestTool = Find-WindowsSdkTool "mt.exe"
& $ManifestTool -nologo -manifest (Join-Path $PSScriptRoot "tekmor.exe.manifest") "-outputresource:$StagedExe;#1"
if ($LASTEXITCODE -ne 0) { throw "Failed to embed the Tekmor application manifest" }

$MsixPath = Join-Path $OutputDir "Tekmor-$Version-windows-$Arch.msix"
if (Test-Path $MsixPath) { Remove-Item -Force $MsixPath }

& $MakeAppx pack /o /d $StageDir /p $MsixPath
if ($LASTEXITCODE -ne 0) { throw "makeappx.exe pack failed" }

$CerPath = Join-Path $OutputDir "Tekmor-$Version-windows-$Arch.cer"
if ([string]::IsNullOrWhiteSpace($PfxPath)) {
    $TempPwd = ConvertTo-SecureString -String "tekmor-self-sign" -Force -AsPlainText
    $Cert = New-SelfSignedCertificate `
        -Type Custom `
        -Subject $Publisher `
        -KeyUsage DigitalSignature `
        -FriendlyName "Tekmor Self-Signed Code Signing" `
        -CertStoreLocation "Cert:\CurrentUser\My" `
        -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")

    $TempPfx = Join-Path $OutputDir "tekmor-selfsigned-$Arch.pfx"
    Export-PfxCertificate -Cert $Cert -FilePath $TempPfx -Password $TempPwd | Out-Null
    Export-Certificate -Cert $Cert -FilePath $CerPath | Out-Null
    Remove-Item "Cert:\CurrentUser\My\$($Cert.Thumbprint)" -ErrorAction SilentlyContinue

    & $SignTool sign /fd SHA256 /a /f $TempPfx /p "tekmor-self-sign" $MsixPath
    if ($LASTEXITCODE -ne 0) { throw "signtool.exe sign failed" }
    Remove-Item -Force $TempPfx -ErrorAction SilentlyContinue
}
else {
    if (-not (Test-Path $PfxPath)) { throw "PFX certificate not found: $PfxPath" }
    & $SignTool sign /fd SHA256 /a /f $PfxPath /p $PfxPassword $MsixPath
    if ($LASTEXITCODE -ne 0) { throw "signtool.exe sign failed" }
    $CertObj = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2($PfxPath, $PfxPassword)
    [System.IO.File]::WriteAllBytes($CerPath, $CertObj.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert))
}

$Hash = (Get-FileHash -Algorithm SHA256 $MsixPath).Hash.ToLowerInvariant()
Set-Content -Path "$MsixPath.sha256" -Value "$Hash  $(Split-Path -Leaf $MsixPath)" -Encoding Ascii
Write-Host "Packaged MSIX: $MsixPath ($Hash)"
Write-Host "Exported public CER: $CerPath"
