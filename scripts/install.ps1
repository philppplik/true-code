# Installs true-code on Windows in one command:
#
#   irm https://raw.githubusercontent.com/philppplik/true-code/main/scripts/install.ps1 | iex
#
# Downloads the newest release binary for this PC's architecture, verifies its
# SHA-256 against the release's SHA256SUMS.txt, installs it to
# %LOCALAPPDATA%\Programs\true-code and adds that folder to your user PATH.
# Nothing is installed when the checksum does not match.

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$repo = 'philppplik/true-code'
$api = "https://api.github.com/repos/$repo/releases/latest"
$headers = @{ 'User-Agent' = 'truecode-install' }

$isArm = $env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64'
$asset = if ($isArm) { 'truecode-windows-arm64.exe' } else { 'truecode-windows-x64.exe' }

Write-Host "Finding the newest true-code release..."
$release = Invoke-RestMethod -Uri $api -Headers $headers
$file = $release.assets | Where-Object { $_.name -eq $asset } | Select-Object -First 1
if (-not $file) {
    throw "Release $($release.tag_name) has no asset named $asset. See https://github.com/$repo/releases/latest"
}

$sumsUrl = "https://github.com/$repo/releases/latest/download/SHA256SUMS.txt"
$sums = (Invoke-WebRequest -Uri $sumsUrl -Headers $headers -UseBasicParsing).Content
$expected = $null
foreach ($line in ($sums -split "`n")) {
    $parts = $line.Trim() -split '\s+'
    if ($parts.Length -ge 2 -and $parts[1].TrimStart('*') -eq $asset) {
        $expected = $parts[0].ToLowerInvariant()
        break
    }
}
if (-not $expected) {
    throw "SHA256SUMS.txt does not list $asset - refusing to install an unverified file."
}

$installDir = Join-Path $env:LOCALAPPDATA 'Programs\true-code'
$target = Join-Path $installDir 'truecode.exe'
$staging = "$target.download"

New-Item -ItemType Directory -Force -Path $installDir | Out-Null
Write-Host "Downloading $asset ($($release.tag_name))..."
Invoke-WebRequest -Uri $file.browser_download_url -Headers $headers -OutFile $staging -UseBasicParsing

$actual = (Get-FileHash -Path $staging -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) {
    Remove-Item -Force $staging -ErrorAction SilentlyContinue
    throw "Checksum mismatch for $asset (expected $expected, got $actual). The download was deleted; nothing was installed."
}
Write-Host "Checksum verified."

# A running truecode.exe cannot be overwritten; move it aside first.
if (Test-Path $target) {
    $backup = "$target.old"
    Remove-Item -Force $backup -ErrorAction SilentlyContinue
    try { Move-Item -Force $target $backup } catch { Remove-Item -Force $target -ErrorAction SilentlyContinue }
}
Move-Item -Force $staging $target

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not $userPath) { $userPath = '' }
$entries = $userPath -split ';' | Where-Object { $_ }
if ($entries -notcontains $installDir) {
    $newPath = (@($entries) + $installDir) -join ';'
    [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    Write-Host "Added $installDir to your user PATH. Open a new terminal to use 'truecode'."
}

$version = & $target --version
Write-Host ""
Write-Host "Installed $version to $target"
Write-Host "Next: open a new terminal and run 'truecode doctor'."
