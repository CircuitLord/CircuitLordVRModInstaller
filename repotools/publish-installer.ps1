param(
    # prerelease for testers, manifests stay untouched so nobody updates to it
    [switch]$Preview,
    [switch]$NoPush
)

# release tag v<version> marked latest, which the download link follows, manifest-v4.json installer and installerLinux and manifest-v3.json installer point at its assets
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "common.ps1")

if (!$NoPush -and (Read-Native git @("-C", $PublicDir, "status", "--porcelain"))) {
    throw "commit the installer repo before publishing"
}

& (Join-Path $PSScriptRoot "build-installer.ps1")
$version = ([version](Get-Item $SetupAsset).VersionInfo.FileVersion).ToString(3)
$assets = @($SetupAsset, $LinuxAsset)

if ($Preview) {
    $tag = "preview-v$version"
    if ($NoPush) {
        foreach ($asset in $assets) { Write-Host "release URL: $(Release-AssetUrl $tag (Split-Path $asset -Leaf))" }
        return
    }
    Publish-ReleaseAsset -Path $assets -Tag $tag -Title "CircuitLord's VR Mod Installer v$version preview" -Notes "Preview build for testing, not offered as an update." -Replace -Prerelease
    Write-Host "published preview v$version to $tag"
    return
}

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

$manifest = Read-Manifest
# 2.0.10 and 2.0.11 only update from an app zip, the first Rust release ships one and installerWindows stays on it
if ($manifest.installerWindows.version -like "2.0.*") {
    Compress-Archive -Path $SetupAsset -DestinationPath $WindowsAppAsset -Force
    $manifest.installerWindows = Release-Info $WindowsAppAsset
    $assets += $WindowsAppAsset
}
$manifest.installer = Release-Info $SetupAsset
$manifest.installerLinux = Release-Info $LinuxAsset
Write-Manifest $manifest
# 2.0.9 and older read manifest-v3.json
$old = Get-Content $LegacyManifestPath -Raw | ConvertFrom-Json
$old.installer = Release-Info $SetupAsset
Write-Manifest $old $LegacyManifestPath

if ($NoPush) {
    Write-Host "prepared installer v$version, manifests updated"
    foreach ($asset in $assets) { Write-Host "release URL: $(Release-AssetUrl $tag (Split-Path $asset -Leaf))" }
    return
}

Publish-ReleaseAsset -Path $assets -Tag $tag -Title "CircuitLord's VR Mod Installer v$version" -Notes "Windows: download CircuitLordVRModInstaller.exe. Steam Frame: CircuitLordVRModInstaller-linux-arm64." -Latest
Commit-Manifest "release installer $version"
Write-Host "published installer v$version"
