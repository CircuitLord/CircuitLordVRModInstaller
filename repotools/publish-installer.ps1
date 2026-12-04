param(
    # also moves old installers reading manifest-v3.json to this release and marks it latest, which the download link follows
    [switch]$Legacy,
    [switch]$NoPush
)

# release tag v<version>, manifest-v4.json installer, installerWindows and installerLinux point at its assets
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "common.ps1")

if (!$NoPush -and (Read-Native git @("-C", $PublicDir, "status", "--porcelain"))) {
    throw "commit the installer repo before publishing"
}

& (Join-Path $PSScriptRoot "build-installer.ps1")
$version = ([version](Get-Item $SetupAsset).VersionInfo.FileVersion).ToString(3)
$tag = "v$version"
$commit = Read-Native git @("-C", $PublicDir, "rev-parse", "HEAD")

function Release-Info([string]$Path) {
    return [pscustomobject]@{
        version = $version
        url = Release-AssetUrl $tag (Split-Path $Path -Leaf)
        sha256 = (Get-FileHash $Path -Algorithm SHA256).Hash.ToLower()
        commit = $commit
    }
}

# old installers update from installer, so it must stay the setup exe
$manifest = [ordered]@{}
foreach ($property in (Read-Manifest).PSObject.Properties) {
    if ($property.Name -in @("installerWindows", "installerLinux")) { continue }
    if ($property.Name -ne "installer") { $manifest[$property.Name] = $property.Value; continue }
    $manifest.installer = Release-Info $SetupAsset
    $manifest.installerWindows = Release-Info $WindowsAppAsset
    $manifest.installerLinux = Release-Info $LinuxAsset
}
Write-Manifest ([pscustomobject]$manifest)
if ($Legacy) {
    $old = Get-Content $LegacyManifestPath -Raw | ConvertFrom-Json
    $old.installer = Release-Info $SetupAsset
    Write-Manifest $old $LegacyManifestPath
}

if ($NoPush) {
    Write-Host "prepared installer v$version, manifests updated"
    foreach ($asset in @($SetupAsset, $WindowsAppAsset, $LinuxAsset)) { Write-Host "release URL: $(Release-AssetUrl $tag (Split-Path $asset -Leaf))" }
    return
}

Publish-ReleaseAsset -Path @($SetupAsset, $WindowsAppAsset, $LinuxAsset) -Tag $tag -Title "CircuitLord's VR Mod Installer v$version" -Notes "Windows: download CircuitLordVRModInstaller.exe. Steam Frame: CircuitLordVRModInstaller-linux-arm64." -Latest:$Legacy
Commit-Manifest "release installer $version"
Write-Host "published installer v$version"
