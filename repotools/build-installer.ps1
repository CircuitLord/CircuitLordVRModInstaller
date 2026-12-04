param(
    # local test builds only, releases use the csproj version
    [string]$Version
)

# builds the Windows setup with the app embedded and the Steam Frame binary into dist
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "common.ps1")

$versionArguments = @(if ($Version) { "-p:Version=$Version" })
Remove-Item $InstallerDist -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $InstallerDist | Out-Null

Write-Host "building Windows setup..."
dotnet build (Join-Path $PublicDir "src\Setup\Setup.csproj") -c Release -v minimal @versionArguments
if ($LASTEXITCODE -ne 0) { throw "setup build failed" }
Copy-Item (Join-Path $PublicDir "src\Setup\bin\Release\net48\CircuitLordVRModInstallerSetup.exe") $SetupAsset
# the app the setup embeds, which installed apps update from
Copy-Item (Join-Path $PublicDir "src\Setup\obj\Release\net48\app.zip") $WindowsAppAsset

Write-Host "building Steam Frame binary..."
$linux = Join-Path $env:TEMP "circuitlord-linux-$PID"
dotnet publish (Join-Path $PublicDir "src\Installer\CircuitLordVRModInstaller.csproj") -f net10.0 -c Release -v minimal -o $linux @versionArguments
if ($LASTEXITCODE -ne 0) { throw "linux build failed" }
Copy-Item (Join-Path $linux "CircuitLordVRModInstaller") $LinuxAsset
Remove-Item $linux -Recurse -Force

Write-Host "built $SetupAsset"
Write-Host "built $WindowsAppAsset"
Write-Host "built $LinuxAsset"
