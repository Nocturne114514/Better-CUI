# 仅对固定在回环地址的隔离后端做结构和控件对照。不会调用 /prompt。
# 若设置 BETTER_CUI_TEST_SERVER 为隔离地址，另上传并回读 alpha-check.png、timing.mp4 和 timing-b.mp4。
# 原版 JS 需要 stage_director.py 的独立测试节点，不能改用日常推理服务。
[CmdletBinding()]
param([switch]$ShotDetect)
$ErrorActionPreference = 'Stop'
$old = $env:BETTER_CUI_DIRECTOR_FIXTURE
$oldShots = $env:BETTER_CUI_SHOT_DETECT
$oldTest = $env:BETTER_CUI_TEST_SERVER
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $info = Invoke-RestMethod 'http://127.0.0.1:18189/object_info/ComfyMiniMaxH3Director' -TimeoutSec 10
    if ($info.ComfyMiniMaxH3Director.python_module -ne 'custom_nodes.better_director_fixture') {
        throw 'Missing isolated Director fixture on port 18189.'
    }
    $python = (Resolve-Path -LiteralPath 'target/test-venv/Scripts/python.exe').Path
    $dir = New-Item -ItemType Directory -Path (Join-Path target ('director-' + [guid]::NewGuid()))
    $env:BETTER_CUI_DIRECTOR_FIXTURE = $dir.FullName
    if ($ShotDetect) {
        $env:BETTER_CUI_SHOT_DETECT = '1'
        $env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
    }
    cargo test --release --locked director_ -- --test-threads=1 --nocapture
    if ($LASTEXITCODE) { throw 'Director Rust tests failed.' }
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Director build failed.' }
    & $python -B -X utf8 scripts/compat/director.py $dir.FullName
    if ($LASTEXITCODE) { throw 'Director reference comparison failed.' }
    # 失败时保留现场。成功时只清理本轮新建的七个合成文件。
    foreach ($name in 'durations.json','edited.json','video.json','stills.json','reel.json','multiav.json','shotcut.json') {
        Remove-Item -LiteralPath (Join-Path $dir.FullName $name)
    }
    if (!(Get-ChildItem -LiteralPath $dir.FullName -Force)) {
        Remove-Item -LiteralPath $dir.FullName
    }
} finally {
    $env:BETTER_CUI_DIRECTOR_FIXTURE = $old
    $env:BETTER_CUI_SHOT_DETECT = $oldShots
    $env:BETTER_CUI_TEST_SERVER = $oldTest
    Pop-Location
}
