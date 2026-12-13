$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$ModelsDir = Join-Path $Root "models"
$LlamaDir = Join-Path $ModelsDir "bin\llama-server"
$LlmDir = Join-Path $ModelsDir "llm"
$AsrDir = Join-Path $ModelsDir "asr"
$TmpDir = Join-Path $ModelsDir "_tmp"

New-Item -ItemType Directory -Force -Path $LlamaDir, $LlmDir, $AsrDir, $TmpDir | Out-Null

function Download-File {
    param(
        [string[]]$Urls,
        [string]$DestPath
    )
    if ((Test-Path $DestPath) -and ((Get-Item $DestPath).Length -gt 0)) {
        Write-Host "[SKIP] Already exists: $DestPath"
        return
    }
    foreach ($url in $Urls) {
        Write-Host "[DOWNLOAD] $url -> $DestPath"
        & curl.exe -fL --retry 3 --retry-delay 2 -C - -o $DestPath $url
        if ($LASTEXITCODE -eq 0 -and (Test-Path $DestPath) -and ((Get-Item $DestPath).Length -gt 0)) {
            Write-Host "[OK] Downloaded: $DestPath"
            return
        }
        Write-Warning "[RETRY] Failed from $url (exit $LASTEXITCODE)"
    }
    throw "Failed to download $DestPath from all mirrors."
}

# 1. llama.cpp CUDA 12.4 binaries + cudart
$LlamaExe = Join-Path $LlamaDir "llama-server.exe"
$GgmlCudaDll = Join-Path $LlamaDir "ggml-cuda.dll"
$CudartDll = Get-ChildItem -Path $LlamaDir -Filter "cudart64_*.dll" -ErrorAction SilentlyContinue | Select-Object -First 1

if (-not ((Test-Path $LlamaExe) -and (Test-Path $GgmlCudaDll) -and $CudartDll)) {
    $LlamaZip = Join-Path $TmpDir "llama-b13171-bin-win-cuda-12.4-x64.zip"
    $CudartZip = Join-Path $TmpDir "cudart-llama-bin-win-cuda-12.4-x64.zip"

    Download-File -Urls @("https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-cuda-12.4-x64.zip") -DestPath $LlamaZip
    Download-File -Urls @("https://github.com/ggml-org/llama.cpp/releases/download/b13171/cudart-llama-bin-win-cuda-12.4-x64.zip") -DestPath $CudartZip

    Write-Host "[EXTRACT] Extracting llama-server + CUDA runtime..."
    Expand-Archive -Path $LlamaZip -DestinationPath $LlamaDir -Force
    Expand-Archive -Path $CudartZip -DestinationPath $LlamaDir -Force

    Remove-Item -Path $LlamaZip, $CudartZip -Force -ErrorAction SilentlyContinue
} else {
    Write-Host "[SKIP] llama-server CUDA binaries already extracted."
}

if (-not (Test-Path $LlamaExe)) {
    throw "Missing llama-server.exe after extraction in $LlamaDir"
}

# 2. Qwen3.5-4B Q4_K_M GGUF
$QwenGguf = Join-Path $LlmDir "Qwen3.5-4B-Q4_K_M.gguf"
Download-File -Urls @(
    "https://hf-mirror.com/unsloth/Qwen3.5-4B-GGUF/resolve/main/Qwen3.5-4B-Q4_K_M.gguf",
    "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/main/Qwen3.5-4B-Q4_K_M.gguf"
) -DestPath $QwenGguf

# 3. Silero VAD + Streaming Paraformer zh-en
$SileroVad = Join-Path $AsrDir "silero_vad.onnx"
Download-File -Urls @("https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx") -DestPath $SileroVad

$TokensTxt = Join-Path $AsrDir "tokens.txt"
$EncoderInt8 = Join-Path $AsrDir "encoder.int8.onnx"
$DecoderInt8 = Join-Path $AsrDir "decoder.int8.onnx"

if (-not ((Test-Path $TokensTxt) -and (Test-Path $EncoderInt8) -and (Test-Path $DecoderInt8))) {
    $ParaTar = Join-Path $TmpDir "sherpa-onnx-streaming-paraformer-bilingual-zh-en.tar.bz2"
    Download-File -Urls @("https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-streaming-paraformer-bilingual-zh-en.tar.bz2") -DestPath $ParaTar

    $ExtractDir = Join-Path $TmpDir "paraformer_extract"
    New-Item -ItemType Directory -Force -Path $ExtractDir | Out-Null
    Write-Host "[EXTRACT] Extracting Streaming Paraformer zh-en..."
    & tar.exe -xjf $ParaTar -C $ExtractDir
    if ($LASTEXITCODE -ne 0) {
        throw "tar.exe extraction failed with code $LASTEXITCODE"
    }

    $NeededNames = @("encoder.int8.onnx", "decoder.int8.onnx", "encoder.onnx", "decoder.onnx", "tokens.txt")
    foreach ($name in $NeededNames) {
        $found = Get-ChildItem -Path $ExtractDir -Filter $name -Recurse -File | Select-Object -First 1
        if ($found) {
            Move-Item -Path $found.FullName -Destination (Join-Path $AsrDir $name) -Force
            Write-Host "[OK] Placed $name into $AsrDir"
        }
    }

    Remove-Item -Path $ParaTar, $ExtractDir -Recurse -Force -ErrorAction SilentlyContinue
} else {
    Write-Host "[SKIP] Streaming Paraformer files already present."
}

# 4. SenseVoice-Small INT8 (2025-09-09) for bidirectional high-accuracy recognition
$SenseVoiceDir = Join-Path $AsrDir "sense-voice"
New-Item -ItemType Directory -Force -Path $SenseVoiceDir | Out-Null
$SvModel = Join-Path $SenseVoiceDir "model.int8.onnx"
$SvTokens = Join-Path $SenseVoiceDir "tokens.txt"

if (-not ((Test-Path $SvModel) -and (Test-Path $SvTokens))) {
    $SvTar = Join-Path $TmpDir "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2"
    Download-File -Urls @("https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2") -DestPath $SvTar

    $SvExtract = Join-Path $TmpDir "sensevoice_extract"
    New-Item -ItemType Directory -Force -Path $SvExtract | Out-Null
    Write-Host "[EXTRACT] Extracting SenseVoice-Small INT8..."
    & tar.exe -xjf $SvTar -C $SvExtract
    if ($LASTEXITCODE -ne 0) {
        throw "tar.exe extraction failed with code $LASTEXITCODE"
    }

    foreach ($name in @("model.int8.onnx", "tokens.txt")) {
        $found = Get-ChildItem -Path $SvExtract -Filter $name -Recurse -File | Select-Object -First 1
        if ($found) {
            Move-Item -Path $found.FullName -Destination (Join-Path $SenseVoiceDir $name) -Force
            Write-Host "[OK] Placed $name into $SenseVoiceDir"
        }
    }

    Remove-Item -Path $SvTar, $SvExtract -Recurse -Force -ErrorAction SilentlyContinue
} else {
    Write-Host "[SKIP] SenseVoice-Small INT8 files already present."
}

Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue

Write-Host "--- VERIFICATION SUMMARY ---"
Get-Item $LlamaExe, $QwenGguf, $SileroVad, $TokensTxt, $EncoderInt8, $DecoderInt8, $SvModel, $SvTokens | Select-Object FullName, @{N="MB";E={[math]::Round($_.Length/1MB,2)}}
