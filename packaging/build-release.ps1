<#
.SYNOPSIS
  Automated Windows release build pipeline for Titan (by Valhalla / AstroMHGN).
  Builds optimized release binary, cleans older Titan / VoxaCore / ValhallaVoice releases,
  packages Portable ZIP, compiles Inno Setup installer, and prints sizes + SHA-256 checksums.
#>

$ErrorActionPreference = "Stop"

$ScriptDir  = Split-Path -Parent $MyInvocation.MyCommand.Path
$RootDir    = Split-Path -Parent $ScriptDir
$TauriConf  = Join-Path $RootDir "src-tauri\tauri.conf.json"
$IconsDir   = Join-Path $RootDir "src-tauri\icons"
$MasterIco  = Join-Path $RootDir "app-icon.png"
$TargetRel  = Join-Path $RootDir "src-tauri\target\release"
$ReleaseDir = Join-Path $RootDir "release"
$IssPath    = Join-Path $ScriptDir "Setup.iss"

# Ensure Cargo & Node are visible on PATH in fresh PowerShell sessions
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\nodejs;$env:PATH"

function Write-Step([string]$Msg) {
    Write-Host ""
    Write-Host "==> $Msg" -ForegroundColor Cyan
}

function Write-Ok([string]$Msg) {
    Write-Host "    [OK] $Msg" -ForegroundColor Green
}

function Write-Warn([string]$Msg) {
    Write-Host "    [WARN] $Msg" -ForegroundColor Yellow
}

# 1. Read version dynamically from tauri.conf.json
Write-Step "Reading version from src-tauri/tauri.conf.json"
$conf = Get-Content $TauriConf -Raw | ConvertFrom-Json
$Version = $conf.version
if (-not $Version) {
    throw "Could not read 'version' from $TauriConf"
}
Write-Ok "Titan version: v$Version"

# 2. Regenerate icons if app-icon.png is newer than icon.ico
$OutIco = Join-Path $IconsDir "icon.ico"
$NeedIcons = $false
if (Test-Path $MasterIco) {
    if (-not (Test-Path $OutIco)) {
        $NeedIcons = $true
    } elseif ((Get-Item $MasterIco).LastWriteTimeUtc -gt (Get-Item $OutIco).LastWriteTimeUtc) {
        $NeedIcons = $true
    }
}

$TauriCmd = Join-Path $RootDir "node_modules\.bin\tauri.cmd"
if (-not (Test-Path $TauriCmd)) {
    throw "Tauri CLI not found at $TauriCmd. Run 'npm.cmd install' first."
}

if ($NeedIcons) {
    Write-Step "app-icon.png changed — regenerating Tauri icons"
    Push-Location $RootDir
    & $TauriCmd icon app-icon.png
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "Icon generation failed" }
    Pop-Location
    Copy-Item (Join-Path $IconsDir "32x32.png") (Join-Path $IconsDir "tray-active.png") -Force
    Write-Ok "Icons regenerated"
} else {
    Write-Ok "Icons up to date"
}

# 3. Build optimized release binary
Write-Step "Building optimized Titan release binary"
Push-Location $RootDir
& $TauriCmd build --no-bundle
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "Release build failed" }
Pop-Location

$ExeSrc = Join-Path $TargetRel "titan.exe"
if (-not (Test-Path $ExeSrc)) {
    throw "Expected release binary not found at $ExeSrc"
}
Write-Ok "Built $ExeSrc"

# 4. Prepare release directory & clean outdated Titan / VoxaCore / ValhallaVoice artifacts
Write-Step "Cleaning outdated releases in ./release/"
New-Item -ItemType Directory -Force -Path $ReleaseDir | Out-Null
foreach ($pattern in @("Titan-v*", "VoxaCore-v*", "ValhallaVoice-v*")) {
    $OldArtifacts = Get-ChildItem -Path $ReleaseDir -Filter $pattern -ErrorAction SilentlyContinue
    foreach ($item in $OldArtifacts) {
        Remove-Item $item.FullName -Recurse -Force
        Write-Host "    Removed outdated: $($item.Name)" -ForegroundColor DarkGray
    }
}
Write-Ok "Release directory clean"

# 5. Create Portable ZIP archive
Write-Step "Creating Portable Win64 ZIP package"
$StageDir = Join-Path $ReleaseDir "_portable_stage"
if (Test-Path $StageDir) { Remove-Item $StageDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $ExeSrc (Join-Path $StageDir "Titan.exe") -Force
$Dlls = Get-ChildItem -Path $TargetRel -Filter "*.dll" -ErrorAction SilentlyContinue
foreach ($dll in $Dlls) {
    Copy-Item $dll.FullName (Join-Path $StageDir $dll.Name) -Force
}

Set-Content -Path (Join-Path $StageDir "portable.flag") -Value "portable=true`n" -Encoding UTF8

$PortableReadme = @"
Titan v$Version — Portable Edition (Win64)
By Valhalla (AstroMHGN) • https://valhallahq.ir

PORTABLE MODE:
  Because 'portable.flag' sits next to Titan.exe, all settings and
  downloaded offline speech models are stored inside .\data\ in this folder.

USAGE:
  1. Place your text cursor inside any app (Browser, Telegram, Word, VS Code, Notepad).
  2. Left-click the floating glass orb (or press Alt+Space) to toggle dictation.
  3. Switch Persian (FA) <-> English (EN) instantly via:
     - Right-click orb -> top FA | EN | Auto switcher
     - Middle-click the orb
     - Global shortcut (default: Alt+Shift+L)
     - System Tray quick menu
  4. Orb wave accent: Turquoise-Green (#12D6B8) = FA, Ice-Neptune Blue (#38BDF8) = EN.

NOTE:
  Delete 'portable.flag' if you prefer storing models in %LOCALAPPDATA%\Titan.
"@
Set-Content -Path (Join-Path $StageDir "README.txt") -Value $PortableReadme -Encoding UTF8

$ZipPath = Join-Path $ReleaseDir "Titan-v$Version-Portable-Win64.zip"
Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal -Force
Remove-Item $StageDir -Recurse -Force
Write-Ok "Created $ZipPath"

# 6. Locate Inno Setup Compiler (ISCC.exe) and compile Setup installer
Write-Step "Compiling Inno Setup installer"
$IsccCandidates = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
)
$IsccPath = $IsccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $IsccPath) {
    $cmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
    if ($cmd) { $IsccPath = $cmd.Source }
}

$SetupPath = Join-Path $ReleaseDir "Titan-v$Version-Setup-Win64.exe"
if ($IsccPath) {
    Write-Ok "Using ISCC: $IsccPath"
    & $IsccPath "/DMyAppVersion=$Version" $IssPath
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed" }
    Write-Ok "Created $SetupPath"
} else {
    Write-Warn "ISCC.exe not found; skipped Setup installer compilation."
}

# 7. Print summary table with file sizes and SHA-256 checksums
Write-Host ""
Write-Host "================= RELEASE ARTIFACTS (Titan v$Version) =================" -ForegroundColor Magenta
$Artifacts = @($ZipPath)
if (Test-Path $SetupPath) { $Artifacts += $SetupPath }
foreach ($art in $Artifacts) {
    $fi = Get-Item $art
    $sizeMb = [math]::Round($fi.Length / 1MB, 2)
    $hash = (Get-FileHash -Path $art -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host ("  File   : {0}" -f $fi.Name) -ForegroundColor White
    Write-Host ("  Size   : {0} MB ({1:N0} bytes)" -f $sizeMb, $fi.Length) -ForegroundColor Gray
    Write-Host ("  SHA256 : {0}" -f $hash) -ForegroundColor Green
    Write-Host ""
}
Write-Host "=======================================================================" -ForegroundColor Magenta
