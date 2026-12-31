# 使用固定的合成计时测试目录巡检报表，避免要求测试机配备 GPU 或用户工作流。
# 两张图分别有 100、101 个相邻间隔，最慢 1% 应向上取整为 1、2 帧。
$ErrorActionPreference = 'Stop'
$report = Join-Path $PSScriptRoot 'profile-workflows.ps1'
$lines = @('tour_hidden=true minimap=true')
foreach ($i in 1,2) {
    $lines += @(
        "workflow=$i scope=root nodes=1 links=0 groups=0"
        "slowest_1pct_mean_ms n=$i gap=4.000 ui=1.000 multiline=0.200 tessellate=0.500 raster=2.000 acquire=0.100 present=0.300 submit=0.100 query=0.100 outside=0.100"
        "multiline_ms p50=0.0$i p95=0.15 p99=0.19"
        'ui=0.20/0.50 tessellate=0.10/0.30 raster=0.50/1.10 composite=0.00/0.00 present=0.10/0.20 pack_after_blit=0.00/0.00 ms (p50/p95)'
        'buffer_acquire=0.01/0.02 submit=0.10/0.15 gpu_query=0.01/0.02 ms (p50/p95)'
        "probe: $($i + 100) frames in 7.00s size=2160x1350 fps=14.5 p50_ms=1.10 p95_ms=2.00 p99_ms=3.10"
    )
}
$lines += 'tour files=2 graphs=2','samples=203 peak_local_bytes=0 peak_nonlocal_bytes=0'
$log = [System.IO.Path]::GetTempFileName()
try {
    # 错误情况要求解析器在预期的检查点拒绝，避免路径错误也被测试当成成功。
    $cases = @(
        @{ Data = $lines }
        @{ Data = $lines -notmatch '^(slowest_1pct_mean_ms |multiline_ms )' }
        @{ Data = $lines -notmatch '^(slowest_1pct_mean_ms |multiline_ms |buffer_acquire=)' }
        @{ Data = $lines -notmatch '^multiline_ms '; Error = 'Missing or duplicate stage records.' }
        @{ Data = $lines -replace ' n=2 ', ' n=1 '; Error = 'Invalid slow frame count.' }
        @{ Data = $lines -replace 'p50=0.02','p50=0.20'; Error = 'Invalid multiline percentiles.' }
    )
    foreach ($case in $cases) {
        Set-Content -LiteralPath $log -Value $case.Data -Encoding Ascii
        try {
            $result = @(& $report -Log $log -Stages)
        } catch {
            if (!$case.Error -or $_.Exception.Message -ne $case.Error) { throw }
            continue
        }
        if ($case.Error -or $result.Count -ne 2) { throw 'Unexpected report result.' }
        if ($case.Data -match '^multiline_ms ') {
            if ($result[0].SlowFrames -ne 1 -or $result[1].SlowFrames -ne 2 -or
                $result[0].MultilineP50ms -ne 0.01 -or $result[1].MultilineP50ms -ne 0.02 -or
                $result[1].SlowRasterMeanMs -ne 2) { throw 'Stage assigned to wrong scene.' }
        } elseif ($result[0].PSObject.Properties['SlowFrames']) {
            throw 'Legacy report acquired fabricated data.'
        }
    }
    "profile_cases=$($cases.Count) ok"
} finally {
    Remove-Item -LiteralPath $log
}

