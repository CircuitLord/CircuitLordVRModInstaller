param([switch]$NoPush)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "common.ps1")

if (!$NoPush -and (Read-Native git @("-C", $PublicDir, "status", "--porcelain"))) {
    throw "commit the installer repo before publishing"
}

& (Join-Path $PSScriptRoot "build-installer.ps1")
$version = ([version](Get-Item $SetupAsset).VersionInfo.FileVersion).ToString(3)
$tag = "vr-mods-installer-v$version"
if ($NoPush) {
    Write-Host "prepared installer v$version"
    foreach ($asset in @($SetupAsset, $WindowsAppAsset, $LinuxAsset)) { Write-Host "release URL: $(Release-AssetUrl $tag (Split-Path $asset -Leaf))" }
    return
}

Publish-ReleaseAsset -Path @($SetupAsset, $WindowsAppAsset, $LinuxAsset) -Tag $tag -Title "CircuitLord's VR Mod Installer v$version" -Notes "Preview release of CircuitLord's multi-game VR mod installer." -Replace -Prerelease
Write-Host "published installer v$version to $tag"
