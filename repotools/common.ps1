$ErrorActionPreference = "Stop"
$PublicDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$PublicSlug = "CircuitLord/CircuitLordVRModInstaller"
# older manifests are frozen for older installers, v3's installer entry follows each release so they update to the latest exe
$ManifestPath = Join-Path $PublicDir "manifest-v4.json"
$LegacyManifestPath = Join-Path $PublicDir "manifest-v3.json"
# build output, the exe keeps the old portable exe name so the latest download link stays valid
$InstallerDist = Join-Path $PublicDir "dist"
$SetupAsset = Join-Path $InstallerDist "CircuitLordVRModInstaller.exe"
$LinuxAsset = Join-Path $InstallerDist "CircuitLordVRModInstaller-linux-arm64"

function Invoke-Native([string]$Exe, [string[]]$Arguments, [switch]$Quiet) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        if ($Quiet) { & $Exe @Arguments 2>&1 | Out-Null }
        else { & $Exe @Arguments 2>&1 | ForEach-Object { Write-Host $_ } }
        return $LASTEXITCODE
    }
    finally { $ErrorActionPreference = $previous }
}

function Read-Native([string]$Exe, [string[]]$Arguments) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try { return (& $Exe @Arguments 2>$null) }
    finally { $ErrorActionPreference = $previous }
}

function Write-Utf8([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text, (New-Object Text.UTF8Encoding $false))
}

function Read-Manifest {
    $manifest = Get-Content $ManifestPath -Raw | ConvertFrom-Json
    if ($manifest.schemaVersion -ne 4) { throw "manifest schema is not supported" }
    return $manifest
}

# Windows PowerShell and PowerShell 7 indent and escape differently, so manifests are reformatted from compact json
# 2-space indent, matching PowerShell 7, keeps diffs to the changed values
function Format-Json([string]$Compact) {
    # Windows PowerShell escapes these, PowerShell 7 leaves them literal
    $unescaped = @{ "0027" = "'"; "003c" = "<"; "003e" = ">"; "0026" = "&" }
    $builder = New-Object Text.StringBuilder
    $depth = 0
    $inString = $false
    for ($i = 0; $i -lt $Compact.Length; $i++) {
        $c = $Compact[$i]
        if ($inString) {
            if ($c -eq [char]'\') {
                $code = if ($Compact[$i + 1] -eq [char]'u') { $Compact.Substring($i + 2, 4).ToLowerInvariant() } else { "" }
                if ($unescaped.ContainsKey($code)) { [void]$builder.Append($unescaped[$code]); $i += 5 }
                else { [void]$builder.Append($c).Append($Compact[++$i]) }
                continue
            }
            if ($c -eq [char]'"') { $inString = $false }
            [void]$builder.Append($c)
        }
        elseif ($c -eq [char]'"') { $inString = $true; [void]$builder.Append($c) }
        elseif ($c -eq [char]'{' -or $c -eq [char]'[') {
            $close = if ($c -eq [char]'{') { [char]'}' } else { [char]']' }
            if ($Compact[$i + 1] -eq $close) { [void]$builder.Append($c).Append($close); $i++; continue }
            $depth++
            [void]$builder.Append($c).Append("`n").Append("  " * $depth)
        }
        elseif ($c -eq [char]'}' -or $c -eq [char]']') {
            $depth--
            [void]$builder.Append("`n").Append("  " * $depth).Append($c)
        }
        elseif ($c -eq [char]',') { [void]$builder.Append(",`n").Append("  " * $depth) }
        elseif ($c -eq [char]':') { [void]$builder.Append(": ") }
        elseif (![char]::IsWhiteSpace($c)) { [void]$builder.Append($c) }
    }
    return $builder.ToString()
}

function Write-Manifest($Manifest, [string]$Path = $ManifestPath) {
    Write-Utf8 $Path ((Format-Json ($Manifest | ConvertTo-Json -Depth 10 -Compress)) + "`n")
}

function Set-Prop($Object, [string]$Name, $Value) {
    if ($Object.PSObject.Properties[$Name]) { $Object.$Name = $Value }
    else { $Object | Add-Member -NotePropertyName $Name -NotePropertyValue $Value }
}

function Release-AssetUrl([string]$Tag, [string]$FileName) {
    return "https://github.com/$PublicSlug/releases/download/$Tag/$FileName"
}

function Publish-ReleaseAsset([string[]]$Path, [string]$Tag, [string]$Title, [switch]$Replace, [switch]$Prerelease, [switch]$Latest) {
    if (!(Get-Command gh -ErrorAction SilentlyContinue)) { throw "gh CLI not found" }
    $exists = (Invoke-Native gh @("release", "view", $Tag, "--repo", $PublicSlug) -Quiet) -eq 0
    if ($exists) {
        $arguments = @("release", "upload", $Tag) + $Path + @("--repo", $PublicSlug)
        if ($Replace) { $arguments += "--clobber" }
        if ((Invoke-Native gh $arguments) -ne 0) { throw "release upload failed" }
        return
    }
    # one argument, Windows PowerShell drops empty ones
    $arguments = @("release", "create", $Tag) + $Path + @("--repo", $PublicSlug, "--title", $Title, "--notes=","--latest=$("$Latest".ToLower())")
    if ($Prerelease) { $arguments += "--prerelease" }
    if ((Invoke-Native gh $arguments) -ne 0) {
        throw "release creation failed"
    }
}

function Commit-Manifest([string]$Message) {
    if ((Invoke-Native git @("-C", $PublicDir, "add", "--", (Split-Path $ManifestPath -Leaf), (Split-Path $LegacyManifestPath -Leaf))) -ne 0) { throw "git add failed" }
    if ((Invoke-Native git @("-C", $PublicDir, "commit", "-m", $Message)) -ne 0) { throw "git commit failed" }
    if ((Invoke-Native git @("-C", $PublicDir, "push", "origin", "HEAD")) -ne 0) { throw "git push failed" }
}
