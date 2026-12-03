<#
.SYNOPSIS
    LucVIa v7 — Generic AMD RDNA2 (8 GB VRAM / 16 GB RAM) Launcher.
.DESCRIPTION
    Launches victory.exe with the unified LucVIa v7 profile:
      - ReVIctory lock-free core + VRAM reservation + soft pages
      - mimalloc + WC/GPU-RO copy-back elision + FILE_PHYSICAL sparse sections
      - blackbebec D3D12 sparse tiled loose shadow windows (VICTORY_WINDOWS_SPARSE)
      - RDNA2-safe MESH_LAUNCH, CARD_STEPS_JOIN=4096, RCAS sharpening, EARLY_DEPTH=0
      - Optional PC AMD FSR 3.1.6 HUDLess 2x Frame Generation (-FrameGen)
      - Prepare used pipelines and report cache coverage without starting the title (-PrepareOnly)
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Exe,

    [string]$DataDir = (Join-Path $env:LOCALAPPDATA "LucVIa"),
    [string]$Console = "series-s",
    [string]$FidelityFxDir = "",
    [double]$Sharpen = 0.0,
    [switch]$FrameGen,
    [switch]$NoSparse,
    [switch]$NoMeshLaunch,
    [switch]$DebugBuild,
    [switch]$PrepareOnly,
    [switch]$SmartWarm,
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$BinName = if ($DebugBuild) { "target\debug\victory.exe" } else { "target\release\victory.exe" }
$VictoryExe = Join-Path $RepoRoot $BinName

if (-not (Test-Path -LiteralPath $VictoryExe)) {
    throw "victory.exe not found at '$VictoryExe'. Run: cargo build --release --bin victory"
}
if (-not (Test-Path -LiteralPath $Exe)) {
    throw "Title executable not found at '$Exe'."
}

$CacheDir = Join-Path $DataDir "cache"
$LogDir   = Join-Path $DataDir "logs"
$SaveDir  = Join-Path $DataDir "saves"
New-Item -ItemType Directory -Force -Path $DataDir, $CacheDir, $LogDir | Out-Null
if (-not $PrepareOnly) {
    New-Item -ItemType Directory -Force -Path $SaveDir | Out-Null
}

$Stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$LogFile = Join-Path $LogDir "lucvia-v7-$Stamp.log"

# Resolve AMD FidelityFX DX12 directory if requested
if ([string]::IsNullOrWhiteSpace($FidelityFxDir)) {
    $LocalFfx = Join-Path $env:LOCALAPPDATA "LucVIa\fidelityfx"
    $RepoFfx  = Join-Path $RepoRoot "bin\fidelityfx-2.4.0"
    if (Test-Path -LiteralPath (Join-Path $LocalFfx "amd_fidelityfx_framegeneration_dx12.dll")) {
        $FidelityFxDir = $LocalFfx
    } elseif (Test-Path -LiteralPath (Join-Path $RepoFfx "amd_fidelityfx_framegeneration_dx12.dll")) {
        $FidelityFxDir = $RepoFfx
    }
}

$EnvMap = [ordered]@{
    VICTORY_CACHE_DIR              = $CacheDir
    VICTORY_DATA_DIR               = $DataDir
    VICTORY_LOG_FILE               = $LogFile
    VICTORY_CONSOLE                = $Console
    # Core ReVIctory proven fast + soft-pages + gpu-opt profile (PORT_CONSTANTS=0 for RDNA2 safety)
    VICTORY_PORT_GUARD             = "1"
    VICTORY_PORT_JOURNAL           = "1"
    VICTORY_PORT_DESCRIPTORS       = "1"
    VICTORY_PORT_CONSTANTS         = "0"
    VICTORY_RELAY                  = "2"
    VICTORY_RELAY_COPY             = "1"
    VICTORY_WIDE_BACK              = "1"
    VICTORY_WIDE_SPIN              = "200"
    VICTORY_CARD_REHASH_RUNS       = "1"
    VICTORY_CARD_BUFFERS_MIN_MB    = "1"
    VICTORY_CARD_BUFFERS_MIN_KB    = "64"
    VICTORY_UP_QUEUE               = "0"
    VICTORY_SEND_STAGE             = "1"
    VICTORY_SUBMIT_PREP            = "full"
    VICTORY_TITLE_SUBMIT_MERGE     = "1"
    VICTORY_TITLE_CBV_ALIGN        = "256"
    VICTORY_TITLE_RING_PAGES       = "64"
    VICTORY_TITLE_PUMP_RETIRE      = "1"
    VICTORY_TITLE_PUMP_POLL        = "1"
    VICTORY_TITLE_PUMP_WAIT_US     = "1500"
    VICTORY_TITLE_POLL_MID         = "1"
    VICTORY_LEGACY_MUL             = "data"
    VICTORY_GPU_ONLY               = "1"
    VICTORY_ASYNC_ALIAS            = "1"
    VICTORY_PLACED_ORDER           = "1"
    VICTORY_PICKED_WRITES          = "2"
    VICTORY_PICKED_MB              = "8"
    VICTORY_PRECISE_BARRIERS       = "1"
    VICTORY_JOIN_COPIES            = "1"
    VICTORY_INDIRECT_WINDOW        = "1"
    VICTORY_INDIRECT_BATCH         = "2"
    VICTORY_INDIRECT_BATCH_WIDE    = "1"
    VICTORY_CLAMP_SCAN             = "1"
    VICTORY_JOIN_SEND              = "1"
    VICTORY_CARD_STEPS             = "2"
    VICTORY_CARD_STEPS_JOIN        = "4096"
    VICTORY_CARD_AWAKE             = "1"
    VICTORY_SHOW_AFTER             = "1"
    VICTORY_TEXTURE_NO_WAIT        = "1"
    VICTORY_SOFT_PAGES             = "1"
    VICTORY_SOFT_TITLE_MAPS        = "2"
    VICTORY_SOFT_WRITE_PAGES       = "1"
    VICTORY_THIN                   = "1"
    VICTORY_THIN_THREADS           = "5"
    VICTORY_LAND_THREADS           = "3"
    VICTORY_SYNC_FINE              = "1"
    VICTORY_FILL_TITLE             = "2"
    VICTORY_LATE_WAIT_LISTS        = "512"
    VICTORY_JOIN_PARTS             = "8"
    VICTORY_UPLOAD_AHEAD           = "1"
    VICTORY_MAP_THREADS            = "1"
    VICTORY_TITLE_PRIORITIES       = "1"
    VICTORY_AMBIENT                = "0.8"
    VICTORY_AMBIENT_AIR            = "1"
    VICTORY_AMBIENT_ALPHA          = "1"
    VICTORY_TABLE_TEMPLATES        = "1"
    VICTORY_DSTORAGE_PRIORITY      = "below"
    VICTORY_PIPELINE_BOOK          = "1"
    VICTORY_PIPELINE_PRELOAD       = "1"
    VICTORY_PIPELINE_WORKERS       = "2"
    VICTORY_PIPELINE_WAIT_MS       = "0"
    VICTORY_PIPELINE_FAST_WAIT_MS  = "20"
    VICTORY_SCREEN_WAIT_MS         = "8"
    # 16 GB RAM + 8 GB VRAM headroom (prevents 0x8007000E shared-GPU OOM on cafe/city exit)
    VICTORY_SEND_BAR               = "0"
    VICTORY_WINDOWS_BAR_MB         = "0"
    VICTORY_WC_NO_BACK             = "1"
    VICTORY_WC_SUBRANGE_NO_BACK    = "1"
    VICTORY_WC_NO_BACK_MIN_KB      = "1024"
    VICTORY_GPU_RO_SKIP            = "1"
    VICTORY_LAND_SKIP              = "1"
    VICTORY_INPLACE                = "1"
    VICTORY_INPLACE_MB             = "512"
    VICTORY_FILE_PHYSICAL          = "0"
    VICTORY_WATCH_LARGE_XMEM       = "1"
    VICTORY_RESIDENCY              = "1"
    VICTORY_POOL_BLOCK_MB          = "8"
    VICTORY_RIPE_BLOCKS            = "0"
    VICTORY_SHOW_NEW_LATER         = "1"
    VICTORY_KEEP_SHOWN             = "2"
    VICTORY_KEEP_SHOWN_FULL        = "1"
    VICTORY_QUEUE_SNAPSHOT         = "1"
    VICTORY_CARD_ROOM_FOR_TARGETS_MB = "1400"
    VICTORY_VRAM_TARGET_PERCENT    = "86"
    VICTORY_TEXTURE_ROOM_PERCENT   = "94"
    VICTORY_TEXTURE_MAX            = "512"
    VICTORY_FULL_SMALL_KB          = "512"
    VICTORY_TEXTURE_LOOK_MS        = "300"
    VICTORY_WHOLE_LEVELS_MS        = "60"
    VICTORY_TEXTURES_LAND_US       = "150"
    VICTORY_TEXTURE_STAGE_MS       = "24"
    VICTORY_TEXTURE_CATCHUP        = "0"
    VICTORY_TEXTURE_TURNS          = "1"
    VICTORY_TEXTURES_IN_PC         = "1"
    VICTORY_TRIM_IDLE              = "1"
    VICTORY_RAW_VIEW_CLAMP         = "1"
    VICTORY_WINDOWS_SPARSE         = "0"
    VICTORY_WINDOW_TAILS           = "1"
    VICTORY_BURY_LAG               = "4"
    VICTORY_WINDOW_BUDGET_MB       = "64"
    VICTORY_SNAPSHOT_POOL          = "24"
    # RDNA2 GPU & visual guardrails (use CLAMP_SCAN + INDIRECT_BATCH_WIDE instead of MESH_LAUNCH by default)
    VICTORY_MESH_LAUNCH            = "0"
    VICTORY_JOIN_BARRIERS          = "1"
    VICTORY_JOIN_BARRIERS_MORE     = "1"
    VICTORY_JOIN_CLAMP_BARRIERS    = "1"
    VICTORY_TARGET_BARRIERS        = "1"
    VICTORY_EARLY_DEPTH            = "0"
    VICTORY_BVH_BUILDER            = "0"
    VICTORY_SHARPEN                = $Sharpen.ToString("0.##", [Globalization.CultureInfo]::InvariantCulture)
    VICTORY_RT_PRESET              = "balanced"
    VICTORY_TITLE_QUALITY          = "volumetricsQuality=0,waterQuality=0,mirrorQuality=0,decalQuality=0,waterLightingQuality=0,waterReflectionQuality=0,waterRefractionQuality=0,waterSimulationQuality=0,scatteringVolumeQuality=0,particleQuality=0,hairQuality=0,terrainShadowQuality=0,textureQuality=0"
    VICTORY_PLANES                 = "1"
    VICTORY_FRAME_INTERVAL_MS      = "0"
    VICTORY_SKIP_BINK              = "intro"
}

if (-not [string]::IsNullOrWhiteSpace($FidelityFxDir)) {
    $EnvMap["VICTORY_FIDELITYFX_DIR"]    = $FidelityFxDir
    $EnvMap["VICTORY_FSR_PC"]            = "1"
    $EnvMap["VICTORY_FSR_VERSION"]       = "3"
    $EnvMap["VICTORY_FRAMEGEN_VERSION"]  = "3"
} else {
    $EnvMap["VICTORY_FSR_PC"]            = "0"
}

if ($FrameGen) {
    if ([string]::IsNullOrWhiteSpace($FidelityFxDir)) {
        throw "-FrameGen requires AMD FidelityFX DX12 DLLs. Place them in '$env:LOCALAPPDATA\LucVIa\fidelityfx' or pass -FidelityFxDir."
    }
    $EnvMap["VICTORY_FSR_FRAMEGEN"]      = "1"
    $EnvMap["VICTORY_FRAMEGEN_HUDLESS"]  = "1"
} else {
    $EnvMap["VICTORY_FSR_FRAMEGEN"]      = "0"
}

foreach ($kv in $EnvMap.GetEnumerator()) {
    [Environment]::SetEnvironmentVariable($kv.Key, $kv.Value, "Process")
}

$ModeLabel = if ($FrameGen) { "FSR 3.1.6 HUDLess 2x FrameGen" } else { "Pure Native RDNA2" }
Write-Host "=== LucVIa v7 ($ModeLabel) ===" -ForegroundColor Cyan
Write-Host "Binary : $VictoryExe"
Write-Host "Title  : $Exe"
Write-Host "Data   : $DataDir"
Write-Host "Log    : $LogFile"

if ($DryRun) {
    Write-Host "[DryRun] Environment configured; skipping launch." -ForegroundColor Yellow
    return
}

if ($PrepareOnly -or $SmartWarm) {
    $WarmFlag = if ($SmartWarm) { "--smart" } else { "--used" }
    & $VictoryExe warm $WarmFlag --jobs 4
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
    & $VictoryExe warm --check
    exit $LASTEXITCODE
}

& $VictoryExe run $Exe --execute --console $Console
exit $LASTEXITCODE
