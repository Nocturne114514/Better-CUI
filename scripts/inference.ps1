# 在项目专用的 18190 服务上复测。普通小模型采样三次，嵌套用例或 SDXL 采样两次，禁止传入工作流路径。
# 训练权重和 CUDA 包都不是 Rust 客户端依赖。启动后端的方法见 docs/inference.md。
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('cpu','cuda','cuda-subgraph','cuda-nested','checkpoint','checkpoint-subgraph','checkpoint-1024')][string]$Device,
      [switch]$ReuseInput,
      [string]$MetricsTarget)

$ErrorActionPreference = 'Stop'
if ($ReuseInput -and $Device -ne 'checkpoint-1024') {
    throw 'Only checkpoint-1024 supports -ReuseInput.'
}
$originalDevice = $env:BETTER_CUI_INFERENCE_DEVICE
$originalDecode = $env:BETTER_CUI_INTERNAL_ONLY
Push-Location (Split-Path $PSScriptRoot -Parent)
function Invoke-InferenceCargo {
    & cargo @args
    if ($LASTEXITCODE) { throw "cargo $args exited with $LASTEXITCODE" }
}

try {
    $Device = $Device.ToLowerInvariant()
    $python = (Resolve-Path target/test-venv/Scripts/python.exe).Path
    $base = 'http://127.0.0.1:18190'
    foreach ($name in 'BCUI_TinyDiffusion', 'BCUI_DeviceReport') {
        $catalog = Invoke-RestMethod "$base/object_info/$name" -TimeoutSec 15
        if (!$catalog.$name) { throw "Missing fixture node $name" }
    }
    if ($Device.StartsWith('checkpoint')) {
        # 仅接受隔离服务中的文件名。上次输出可能携带权重名，不能覆盖或误拿来比对。
        $model = $env:BETTER_CUI_TEST_CHECKPOINT
        if (!$model -or $model -match '[\\/:]' -or !$model.EndsWith('.safetensors')) {
            throw 'Set BETTER_CUI_TEST_CHECKPOINT to an isolated safetensors filename.'
        }
        foreach ($suffix in 'result.png','workflow.json') {
            if (Test-Path -LiteralPath "target/$Device-$suffix") {
                throw "Move the previous target/$Device-$suffix before rerunning."
            }
        }
    }
    if ($Device -eq 'cuda-nested' -and (Get-ChildItem -Path 'target/tiny-cuda-nested-*' -File)) {
        throw 'Move previous target/tiny-cuda-nested-* artifacts before rerunning.'
    }
    $env:BETTER_CUI_INFERENCE_DEVICE = $Device
    $env:BETTER_CUI_INTERNAL_ONLY = '1'
    # 分开测量原生窗口与离屏重放。原版对照只在本轮 PNG 已生成时启动。
    # 原版对照会调用普通发行版导出 API。测量版本单独链接，失败时也不会覆盖用户的启动程序。
    if (!$MetricsTarget) {
        $metadata = Invoke-InferenceCargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
        $MetricsTarget = Join-Path ($metadata.build_directory ?? $metadata.target_directory) 'inference'
    }
    $ordinary = [IO.Path]::GetFullPath((Join-Path $PWD 'target'))
    if ([IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($MetricsTarget)) -eq $ordinary) {
        throw 'Use a separate directory for the metrics build.'
    }
    Invoke-InferenceCargo build --release --locked
    $probeArgs = @('--inference-probe', $Device)
    if ($ReuseInput) { $probeArgs += '--reuse-input' }
    Invoke-InferenceCargo run --release --locked --features metrics --target-dir $MetricsTarget '--' @probeArgs
    if (!$Device.StartsWith('checkpoint') -and $Device -ne 'cuda-nested') {
        Invoke-InferenceCargo test --release --locked tiny_live_inference_roundtrip '--' --ignored --nocapture
    }
    & $python -s -X utf8 scripts/compat/inference.py $Device
    if ($LASTEXITCODE) { throw 'Reference comparison failed.' }
} finally {
    $env:BETTER_CUI_INFERENCE_DEVICE = $originalDevice
    $env:BETTER_CUI_INTERNAL_ONLY = $originalDecode
    Pop-Location
}
