param(
    # local test builds only, releases use the Cargo.toml version
    [string]$Version
)

# local builds of the Windows exe and the Steam Frame binary into dist, releases build in .github/workflows/release-installer.yml
# the Frame binary cross builds in Docker, see frame.Dockerfile
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "common.ps1")

if ($Version) { $env:INSTALLER_VERSION = $Version }
Remove-Item $InstallerDist -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $InstallerDist | Out-Null
Push-Location $PublicDir
try {
    Write-Host "building Windows exe..."
    if ((Invoke-Native "cargo" @("build", "--release")) -ne 0) { throw "windows build failed" }
    # the exe is its own setup
    Copy-Item (Join-Path $PublicDir "target\release\CircuitLordVRModInstaller.exe") $SetupAsset

    Write-Host "building Steam Frame binary..."
    $image = "circuitlord-frame-build"
    if ((Invoke-Native "docker" @("build", "-t", $image, "-f", (Join-Path $PSScriptRoot "frame.Dockerfile"), $PSScriptRoot)) -ne 0) { throw "frame build image failed" }
    # target and registry stay in volumes, building on the Windows mount is slow
    $build = "cargo build --release --target aarch64-unknown-linux-gnu && cp /target/aarch64-unknown-linux-gnu/release/CircuitLordVRModInstaller /dist/$(Split-Path $LinuxAsset -Leaf)"
    $arguments = @("run", "--rm", "-v", "${PublicDir}:/src", "-v", "${InstallerDist}:/dist", "-v", "circuitlord-frame-target:/target", "-v", "circuitlord-cargo-registry:/usr/local/cargo/registry", "-e", "CARGO_TARGET_DIR=/target")
    if ($Version) { $arguments += @("-e", "INSTALLER_VERSION=$Version") }
    if ((Invoke-Native "docker" ($arguments + @($image, "sh", "-c", $build))) -ne 0) { throw "frame build failed" }
}
finally {
    Pop-Location
    Remove-Item Env:INSTALLER_VERSION -ErrorAction SilentlyContinue
}

Write-Host "built $SetupAsset"
Write-Host "built $LinuxAsset"
