[CmdletBinding()]
param(
    [string]$ModelFile,
    [string]$ModelRoot = (Join-Path $env:USERPROFILE 'AIModels/llama'),
    [string]$ModelPattern = 'Qwen3.5-4B-Q6_K.gguf',
    [ValidateRange(0, 999)] [int]$GpuLayers = 99,
    [ValidateRange(1, 65535)] [int]$WebPort = 3000,
    [switch]$StartBlender,
    [switch]$NativeArt,
    [string]$ReviewModelFile,
    [string]$VisionProjector,
    [string]$BlenderExe = 'C:/Program Files/Blender Foundation/Blender 4.5/blender.exe',
    [string]$BlendFile
)

$ErrorActionPreference = 'Stop'
if ($NativeArt) { $env:KEF_BLENDER_EXE = (Resolve-Path -LiteralPath $BlenderExe).Path }
$project = Split-Path $PSScriptRoot -Parent
$web = Join-Path $project 'web'
$runtime = Join-Path $project '.runtime'
New-Item -ItemType Directory -Force $runtime | Out-Null

if (-not $env:KEF_API_PORT) { $env:KEF_API_PORT = '4710' }
if (-not $env:KEF_BLENDER_PORT) { $env:KEF_BLENDER_PORT = '9876' }
if (-not $env:KEF_MODEL_URL) { $env:KEF_MODEL_URL = 'http://127.0.0.1:8081/v1' }

function Test-LocalPort([int]$Port) {
    $client = [System.Net.Sockets.TcpClient]::new()
    try { return $client.ConnectAsync('127.0.0.1', $Port).Wait(800) -and $client.Connected }
    catch { return $false }
    finally { $client.Dispose() }
}

function Start-LocalProcess([string]$Name, [string]$Path, [string]$Arguments, [string]$Directory) {
    $params = @{
        FilePath = $Path
        WorkingDirectory = $Directory
        WindowStyle = 'Hidden'
        RedirectStandardOutput = Join-Path $runtime "$Name.out"
        RedirectStandardError = Join-Path $runtime "$Name.err"
        PassThru = $true
    }
    if ($Arguments) { $params.ArgumentList = $Arguments }
    Start-Process @params
}

function Wait-LocalPort([int]$Port, [System.Diagnostics.Process]$Process, [string]$Name) {
    $until = [DateTime]::UtcNow.AddSeconds(45)
    while ([DateTime]::UtcNow -lt $until) {
        if (Test-LocalPort $Port) { return }
        if ($Process.HasExited) { throw "$Name exited. Check $runtime/$Name.err." }
        Start-Sleep -Milliseconds 300
    }
    throw "$Name is still starting. Check $runtime/$Name.out and $runtime/$Name.err."
}

if ($StartBlender -and -not (Test-LocalPort $env:KEF_BLENDER_PORT)) {
    $blenderPath = (Resolve-Path -LiteralPath $BlenderExe).Path
    $boot = Join-Path $project 'blender/start_mcp.py'
    $argsLine = "--python `"$boot`""
    if ($BlendFile) {
        $blendPath = (Resolve-Path -LiteralPath $BlendFile).Path
        $argsLine = "`"$blendPath`" $argsLine"
    }
    # Blender is the interactive editor and needs a visible window.
    $blenderProcess = Start-Process -FilePath $blenderPath -ArgumentList $argsLine -WorkingDirectory $project -PassThru -RedirectStandardOutput (Join-Path $runtime 'blender.out') -RedirectStandardError (Join-Path $runtime 'blender.err')
    Wait-LocalPort $env:KEF_BLENDER_PORT $blenderProcess 'blender'
}

function Get-VisionProjectorPath([string]$Model) {
    if ($VisionProjector) { return (Resolve-Path -LiteralPath $VisionProjector).Path }
    $matchesFound = @(Get-ChildItem -LiteralPath (Split-Path $Model) -Filter 'mmproj*.gguf' -File)
    if ($matchesFound.Count -ne 1) { throw 'Pass -VisionProjector with the matching mmproj GGUF.' }
    return $matchesFound[0].FullName
}

if ($NativeArt -and $ReviewModelFile) {
    if (-not $env:KEF_STUDIO_REVIEW_URL) { $env:KEF_STUDIO_REVIEW_URL = 'http://127.0.0.1:8083/v1' }
    $reviewAddress = [uri]$env:KEF_STUDIO_REVIEW_URL
    if ($reviewAddress.Host -ne '127.0.0.1' -or $reviewAddress.AbsolutePath.TrimEnd('/') -ne '/v1') {
        throw 'A managed reviewer requires a local 127.0.0.1 /v1 address.'
    }
    if ($reviewAddress.Port -eq ([uri]$env:KEF_MODEL_URL).Port) { throw 'Choose distinct author and reviewer ports.' }
    if (-not (Test-LocalPort $reviewAddress.Port)) {
        $reviewPath = (Resolve-Path -LiteralPath $ReviewModelFile).Path
        $projector = Get-VisionProjectorPath $reviewPath
        $reviewArgs = "-m `"$reviewPath`" --mmproj `"$projector`" --host 127.0.0.1 --port $($reviewAddress.Port) -c 16384 -ngl $GpuLayers -np 1 --reasoning-budget 0"
        $reviewProcess = Start-LocalProcess 'review' (Get-Command llama-server.exe).Source $reviewArgs $project
        Wait-LocalPort $reviewAddress.Port $reviewProcess 'review'
    }
}

$modelAddress = [uri]$env:KEF_MODEL_URL
if (-not (Test-LocalPort $modelAddress.Port)) {
    if ($modelAddress.Host -ne '127.0.0.1' -or $modelAddress.AbsolutePath.TrimEnd('/') -ne '/v1') {
        throw 'Start the inference service specified by KEF_MODEL_URL before launching KefDomain.'
    }
    if (-not $ModelFile) {
        $candidate = Get-ChildItem -LiteralPath $ModelRoot -Recurse -File -Filter $ModelPattern -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($candidate) { $ModelFile = $candidate.FullName }
    }
    if (-not $ModelFile) { throw "No $ModelPattern found under $ModelRoot. Pass -ModelFile with your local GGUF." }
    $gguf = (Resolve-Path -LiteralPath $ModelFile).Path
    $llama = (Get-Command llama-server.exe).Source
    $alias = [IO.Path]::GetFileNameWithoutExtension($gguf)
    $modelArgs = "-m `"$gguf`" --alias `"$alias`" --host 127.0.0.1 --port $($modelAddress.Port) -c 8192 -ngl $GpuLayers -np 1 --reasoning-budget 0"
    if ($NativeArt -and -not $env:KEF_STUDIO_REVIEW_URL) {
        $projector = Get-VisionProjectorPath $gguf
        $modelArgs += " --mmproj `"$projector`""
    }
    $modelProcess = Start-LocalProcess 'model' $llama $modelArgs $project
    Wait-LocalPort $modelAddress.Port $modelProcess 'model'
}

Push-Location $project
try {
    if (-not (Test-LocalPort $env:KEF_API_PORT)) {
        cargo build --release --locked
        if ($LASTEXITCODE) { throw 'Rust build failed.' }
        $engineProcess = Start-LocalProcess 'engine' (Join-Path $project 'target/release/kefdomain.exe') '' $project
        Wait-LocalPort $env:KEF_API_PORT $engineProcess 'engine'
    }
    if (-not (Test-LocalPort $WebPort)) {
        npm --prefix $web ci
        if ($LASTEXITCODE) { throw 'Next.js dependency installation failed.' }
        npm --prefix $web run build
        if ($LASTEXITCODE) { throw 'Next.js build failed.' }
        $nextProcess = Start-LocalProcess 'web' (Get-Command node.exe).Source "node_modules/next/dist/bin/next start --hostname 127.0.0.1 --port $WebPort" $web
        Wait-LocalPort $WebPort $nextProcess 'web'
    }
}
finally { Pop-Location }

Write-Host "KefDomain is available at http://127.0.0.1:$WebPort"
if (-not (Test-LocalPort $env:KEF_BLENDER_PORT)) {
    Write-Host 'Start the MCP server in Blender or run this launcher with -StartBlender.'
}
