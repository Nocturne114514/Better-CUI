# 隐藏窗口使用真实软件绘制和提交路径。只有带 metrics 的本地程序支持此探针。
# 比较两版时轮换先后顺序，减少温度或后台负载随时间变化造成的偏差。
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Video,
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\release\Better-CUI.exe'),
    [string]$Reference,
    [ValidateRange(1, 30)][int]$Runs = 3
)
$ErrorActionPreference = 'Stop'
$clip = (Get-Item -LiteralPath $Video).FullName
$apps = @{ current = (Get-Item -LiteralPath $Executable).FullName }
if ($Reference) { $apps.reference = (Get-Item -LiteralPath $Reference).FullName }
$prior = $env:BETTER_CUI_INTERNAL_ONLY
try {
    $env:BETTER_CUI_INTERNAL_ONLY = '1'
    foreach ($i in 1..$Runs) {
        $order = if ($i % 2) { 'reference', 'current' } else { 'current', 'reference' }
        foreach ($key in $order) {
            if (!$apps.ContainsKey($key)) { continue }
            $program = $apps[$key]
            $lines = & $program --video-probe-hidden $clip
            if ($LASTEXITCODE -ne 0) { throw "Probe failed ($key, $i)" }
            # 只保存统计行。缺少 DXGI 样本或解码器走了其他路径时应拒绝比较。
            if ($lines -notcontains 'video_hidden=true' -or
                !($lines -match '^decoder=in_process_(openh264|mf_cpu)$') -or
                !($lines -match '^samples=[1-9][0-9]* peak_local_bytes=\d+ peak_nonlocal_bytes=\d+$') -or
                !($lines -match '^media_frames=[1-9][0-9]* ') -or
                !($lines -match '^video_first_ms=.* max_loop_gap_ms=') -or
                !($lines -match '^video_buffering_ms=')) {
                throw "Missing playback metrics ($key, $i)"
            }
            "run=$i variant=$key"
            $lines | Where-Object { $_ -match '^(decoder=|video_|indexed_frames=|media_frames=|probe:|samples=)' }
        }
    }
} finally {
    $env:BETTER_CUI_INTERNAL_ONLY = $prior
}
