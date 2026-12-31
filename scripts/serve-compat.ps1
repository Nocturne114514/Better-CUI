# 在已准备的 Windows 测试副本中启动完整 CPU 回归环境，不下载依赖或修改用户安装。
# 批量图像插件到执行时才加载 color-matcher，先检查独立依赖目录，避免整轮跑完才发现缺包。
[CmdletBinding()]
param([switch]$CheckOnly, [switch]$ShotDetect, [switch]$MMAudio)
$ErrorActionPreference = 'Stop'
$oldPath = $env:PYTHONPATH
$oldEncoding = $env:PYTHONUTF8
$oldBytecode = $env:PYTHONDONTWRITEBYTECODE
$fixtures = @(
    'better_cui_fixture'
    'ComfyUI-VideoHelperSuite'
    'better_kj_fixture'
    'better_seed_fixture'
    'better_rtx_schema'
    'better_queue_fixture'
    'better_switch_fixture'
    'better_moss_fixture'
    'better_save_fixture'
    'better_assist_fixture'
    'better_board_fixture'
    'better_batch_fixture'
    'better_reca_fixture'
    'better_rife_fixture'
    'better_impact_fixture'
    'better_loop_fixture'
    'better_rg_fixture'
    'better_director_fixture'
    'better_h3_fixture'
)
# 此开关只为固定版本导演台的合成测试片开放检测路由。
if ($ShotDetect) { $fixtures += 'better_shot_fixture' }
# 两版上游共同声明的四个节点，仅检查控件，不启用模型加载。
if ($MMAudio) { $fixtures += 'better_mmaudio_fixture' }
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $python = (Resolve-Path -LiteralPath 'target/test-venv/Scripts/python.exe').Path
    $env:PYTHONPATH = (Resolve-Path -LiteralPath 'target/batch-python').Path
    $env:PYTHONUTF8 = '1'
    $env:PYTHONDONTWRITEBYTECODE = '1'
    if (!(Test-Path -LiteralPath 'target/comfy-test/main.py' -PathType Leaf)) {
        throw 'Missing target/comfy-test/main.py'
    }
    foreach ($item in $fixtures) {
        if (!(Test-Path -LiteralPath "target/comfy-test/custom_nodes/$item" -PathType Container)) {
            throw "Missing isolated fixture: $item"
        }
    }
    & $python -s -c 'from color_matcher import ColorMatcher'
    if ($LASTEXITCODE -ne 0) { throw 'Missing color-matcher. See docs/batch-io.md.' }
    if ($ShotDetect) {
        & $python -s -c 'import scenedetect, cv2'
        if ($LASTEXITCODE -ne 0) { throw 'Missing shot detection dependencies. See docs/director.md.' }
    }
    if ($CheckOnly) {
        Write-Output "fixtures=$($fixtures.Count) color_matcher=ok"
        return
    }
    # 固定回环地址、测试端口和白名单。真实模型与独立 GPU 校准节点不在本次启动范围内。
    & $python -s target/comfy-test/main.py --cpu --listen 127.0.0.1 --port 18189 `
        --disable-all-custom-nodes --whitelist-custom-nodes @fixtures --disable-auto-launch
    if ($LASTEXITCODE -ne 0) { throw "CPU server exited ($LASTEXITCODE)" }
} finally {
    $env:PYTHONPATH = $oldPath
    $env:PYTHONUTF8 = $oldEncoding
    $env:PYTHONDONTWRITEBYTECODE = $oldBytecode
    Pop-Location
}
