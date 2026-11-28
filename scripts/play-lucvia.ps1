# LucVIa Launcher — Xbox Series S -> Windows D3D12 (AMD RDNA2 / RX 6600 8GB Tuned)
#
# Usage:
#   .\scripts\play-lucvia.ps1 -Exe "C:\Path\To\title.exe"
#
# Optional flags:
#   -Preset       FSR1080p (default, 1920x1080), FSR936p (1664x936), FSR720p (1280x720)
#   -Profile      Stable (default, 8GB VRAM + 16GB RAM safe) or Fast
#   -Lighting     Adaptive (default SH bounce), Reference, or Constant
#   -AsyncReadback  Enables VICTORY_RELAY=1 alongside VICTORY_LATE_WAIT=2
#   -WarmPipelines  Used (default), All, or Off

param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateSet('FSR1080p', 'FSR936p', 'FSR720p')][string]$Preset = 'FSR1080p',
    [ValidateSet('Stable', 'Fast')][string]$Profile = 'Stable',
    [ValidateSet('Adaptive', 'Reference', 'Constant')][string]$Lighting = 'Adaptive',
    [ValidateSet('Used', 'All', 'Off')][string]$WarmPipelines = 'Used',
    [switch]$AsyncReadback,
    [ValidateSet('release', 'diag')][string]$Build = 'release',
    [string]$CacheDir = $(Join-Path $env:LOCALAPPDATA 'LucVIa\cache'),
    [string]$DataDir = $(Join-Path $env:LOCALAPPDATA 'LucVIa\data'),
    [hashtable]$More = @{}
)

$ErrorActionPreference = 'Stop'
$repoDir = Split-Path -Parent $PSScriptRoot
$runner = Join-Path $repoDir "target\$Build\victory.exe"

if (-not (Test-Path -LiteralPath $runner -PathType Leaf)) {
    throw "Missing build at $runner. Run: cargo build --release --bin victory"
}
if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) {
    throw "Title executable not found: $Exe"
}

$Exe = (Resolve-Path -LiteralPath $Exe).Path
$logsDir = Join-Path $DataDir 'logs'
$savesDir = Join-Path $DataDir 'saves'
New-Item -ItemType Directory -Force -Path $logsDir, $savesDir, $CacheDir | Out-Null

# Clear inherited VICTORY_* flags while keeping explicit overrides below.
Get-ChildItem Env:VICTORY_* -ErrorAction SilentlyContinue | ForEach-Object { Remove-Item "Env:$($_.Name)" }

$outputSize = switch ($Preset) {
    'FSR1080p' { '1920x1080' }
    'FSR936p'  { '1664x936' }
    'FSR720p'  { '1280x720' }
}

$env:VICTORY_CACHE_DIR = $CacheDir
$env:VICTORY_DATA_DIR  = $savesDir

# Display: Rockstar native 2/3 TAAU + 2-plane crisp UI + scene-only 5-tap RCAS sharpening
$env:VICTORY_UPSCALER = '6'
$env:VICTORY_OUTPUT   = $outputSize
$env:VICTORY_PLANES   = '1'
$env:VICTORY_SHARPEN  = '0.35'
$env:VICTORY_VSYNC    = '0'

# Renderer Ports (zero-crash RDNA2 configuration; PORT_DESCRIPTORS left off)
$env:VICTORY_PORT_CONSTANTS       = '1'
$env:VICTORY_PORT_CBV             = '1'
$env:VICTORY_PORT_DESCRIPTORS     = '0'
$env:VICTORY_PORT_GUARD           = '1'
$env:VICTORY_PORT_JOURNAL         = '1'
$env:VICTORY_PORT_CONSTANTS_ORDER = '1'

# CPU/GPU pipelining, mesh launch & zero-copy optimizations
$env:VICTORY_THIN               = '0'
$env:VICTORY_JOIN_PARTS         = '0'
$env:VICTORY_REAPER             = '1'
$env:VICTORY_TEXBACK_FREE       = '1'
$env:VICTORY_SUBMIT_FRAMES      = '1'
$env:VICTORY_FILL_FORWARD       = '1'
$env:VICTORY_PLACED_ORDER       = '1'
$env:VICTORY_COPY_AHEAD         = '0'
$env:VICTORY_WIDE_BACK          = '1'
$env:VICTORY_CARD_STEPS         = '2'
$env:VICTORY_CARD_STEPS_JOIN    = '4096'
$env:VICTORY_INDIRECT_BATCH     = '2'
$env:VICTORY_INDIRECT_WINDOW    = '1'
$env:VICTORY_MESH_LAUNCH        = '1'
$env:VICTORY_RAW_VIEW_CLAMP     = '1'
$env:VICTORY_GPU_RO_SKIP        = '1'
$env:VICTORY_WATCH_LARGE_XMEM   = '1'
$env:VICTORY_TEXTURE_TURNS      = '1'
$env:VICTORY_TEXTURES_IN_PC     = '1'
$env:VICTORY_JOIN_COPIES        = '1'
$env:VICTORY_CARD_REHASH_RUNS   = '1'
$env:VICTORY_MAP_THREADS        = '1'
$env:VICTORY_TITLE_PRIORITIES   = '0'
$env:VICTORY_CARD_AWAKE         = '1'
$env:VICTORY_SHOW_AFTER         = '1'
$env:VICTORY_TEXTURE_NO_WAIT    = '1'
$env:VICTORY_D3D12_DRED         = 'light'

# Lighting & RDNA2 accuracy guards
$env:VICTORY_BVH_BUILDER = '0'
$env:VICTORY_EARLY_DEPTH = '0'
switch ($Lighting) {
    'Adaptive' {
        $env:VICTORY_AMBIENT     = '1.05'
        $env:VICTORY_AMBIENT_AIR = '1.25'
    }
    'Reference' { $env:VICTORY_AMBIENT = '0.82' }
    'Constant'  { $env:VICTORY_AMBIENT = 'constant:0.55' }
}

# 8 GB VRAM / 16 GB system RAM residency guard
$env:VICTORY_RESIDENCY               = '1'
$env:VICTORY_RESIDENCY_LIMITED       = '1'
$env:VICTORY_WORKING_SET_MB          = '0'
$env:VICTORY_DSTORAGE_IO             = 'direct'
$env:VICTORY_LEVELS_ON_DEMAND        = '0'
$env:VICTORY_CARD_BUFFERS_MIN_MB     = '1'
$env:VICTORY_CARD_BUFFERS_MB         = '960'
$env:VICTORY_CARD_LARGE_RESERVE_MB   = '384'
$env:VICTORY_CARD_ROOM_FOR_TARGETS_MB = '1536'
$env:VICTORY_SYNC_FINE               = '1'
$env:VICTORY_PIPELINE_WAIT_MS        = '25'
$env:VICTORY_HELD_FRAME_MS           = '20000'
$env:VICTORY_PIPELINE_NOW_FIRST      = '1'
$env:VICTORY_AMBIENT_ASIDE           = '1'
$env:VICTORY_SEND_PASS_AWAY          = '1'
$env:VICTORY_PIPELINE_BOOK           = '1'
$env:VICTORY_LOG                     = 'info'

if ($Profile -eq 'Stable') {
    $env:VICTORY_TEXTURE_BUDGET_MB    = '2560'
    $env:VICTORY_TEXTURE_ROOM_PERCENT = '90'
    $env:VICTORY_LEVELS_MIN_KB        = '512'
    $env:VICTORY_TEXTURE_STAGE_MB     = '32'
    $env:VICTORY_TEXTURE_CATCHUP      = '0'
    $env:VICTORY_POOL_FULLEST         = '1'
    $env:VICTORY_POOL_CREDIT_MB       = '128'
    $env:VICTORY_BAKE_SOURCES         = '1'
    $env:VICTORY_BAKE_EXACT           = '1'
    $env:VICTORY_BAKE_TEXTURES_MS     = '24'
    $env:VICTORY_KEEP_FREED           = '0'
    $env:VICTORY_RIPE_BLOCKS          = '1'
    $env:VICTORY_WINDOW_BUDGET_MB     = '768'
    $env:VICTORY_WINDOW_KB            = '256'
    $env:VICTORY_WINDOW_TAILS         = '1'
    $env:VICTORY_UPLOAD_AHEAD         = '0'
    $env:VICTORY_UP_QUEUE             = '0'
    $env:VICTORY_SUBMIT_DEPTH         = '16'
    $env:VICTORY_LATE_WAIT            = '2'
    $env:VICTORY_RELAY                = if ($AsyncReadback) { '1' } else { '0' }
    $env:VICTORY_RELAY_COPY           = '0'
    $env:VICTORY_PIPELINE_WORKERS     = '2'
} else {
    $env:VICTORY_TEXTURE_ROOM_PERCENT = '92'
    $env:VICTORY_UPLOAD_AHEAD         = '1'
    $env:VICTORY_UP_QUEUE             = '1'
    $env:VICTORY_SUBMIT_DEPTH         = '64'
    $env:VICTORY_LATE_WAIT            = '2'
    $env:VICTORY_RELAY                = '2'
    $env:VICTORY_RELAY_COPY           = '1'
    $env:VICTORY_PIPELINE_WORKERS     = '3'
}

foreach ($k in $More.Keys) {
    Set-Item "Env:$k" ([string]$More[$k])
}

if ($WarmPipelines -ne 'Off') {
    $book = Join-Path $CacheDir 'pipelines\known-pipelines.bin'
    if (Test-Path -LiteralPath $book -PathType Leaf) {
        $warmArgs = @('warm', '--jobs', '2')
        if ($WarmPipelines -eq 'Used') { $warmArgs += @('--used', '--limit', '256') }
        & $runner @warmArgs
    }
}

Push-Location $repoDir
try {
    & $runner run --console series-s --execute $Exe
} finally {
    Pop-Location
}
