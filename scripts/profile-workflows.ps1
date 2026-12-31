# 真实画布分图测量。构建与统计留在 PowerShell，所有采样在被测 Rust 进程内完成。
# -Log 仅复核已有日志，不启动窗口。两种入口都不把原始文件名或摘要写入输出。
[CmdletBinding(DefaultParameterSetName = 'Measure')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Measure')]
    [string]$WorkflowDir,
    # 隐藏窗口仍调用 softbuffer 提交，但 Windows 的提交开销通常较低，必须和可见窗口分开报告。
    [Parameter(ParameterSetName = 'Measure')]
    [switch]$Hidden,
    [Parameter(ParameterSetName = 'Measure')]
    [switch]$NoMinimap,
    [Parameter(Mandatory, ParameterSetName = 'Report')]
    [string]$Log,
    # 旧版巡检没有分阶段计时。只有显式请求时才要求每张画布提供这组数据。
    [switch]$Stages
)
$ErrorActionPreference = 'Stop'

function Get-WorkflowDigestList([string]$Directory) {
    # 与 Rust 一样，只检查目录第一层的普通 JSON 文件。不递归跟随链接。
    $files = Get-ChildItem -LiteralPath $Directory -File -Force |
        Where-Object { $_.Extension -eq '.json' -and !($_.Attributes -band [IO.FileAttributes]::ReparsePoint) } |
        Sort-Object Name
    foreach ($file in $files) {
        (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
    }
}

if ($PSCmdlet.ParameterSetName -eq 'Measure') {
    if ($env:OS -ne 'Windows_NT') { throw 'DXGI measurement needs Windows.' }
    $folder = (Resolve-Path -LiteralPath $WorkflowDir).Path
    $before = @(Get-WorkflowDigestList $folder)
    if (!$before.Count) { throw 'No workflow JSON found.' }
    Push-Location (Split-Path -Parent $PSScriptRoot)
    try {
        & cargo build --release --locked --features metrics
        if ($LASTEXITCODE) { throw 'Metrics build failed.' }
        $flags = @('--probe-dir', $folder)
        if ($Hidden) { $flags += '--hidden' }
        if ($NoMinimap) { $flags += '--no-minimap' }
        $lines = @(& ./target/release/Better-CUI.exe @flags | ForEach-Object {
            Write-Verbose $_
            $_
        })
        if ($LASTEXITCODE) { throw 'Incomplete tour.' }
    } finally {
        try {
            & cargo build --release --locked
            if ($LASTEXITCODE) { throw 'Could not restore the ordinary release build.' }
        } finally { Pop-Location }
    }
    $after = @(Get-WorkflowDigestList $folder)
    if (($before -join ',') -ne ($after -join ',')) { throw 'Workflow files changed during measurement.' }
    $lines += 'source_digests=unchanged'
} else {
    $lines = Get-Content -LiteralPath $Log
}

# 旧日志未包含模式标识；旧版没有隐藏模式，也没有小地图。禁止混用标记或
# 把单张复测作为完整目录统计，避免默认设置改变后悄悄混淆两种提交方式。
$labels = @($lines -match '^tour_hidden=')
$hiddenWindow = $false
$mapEnabled = $false
if ($labels.Count) {
    if ($labels.Count -ne 1 -or $labels[0] -notmatch '^tour_hidden=(true|false) minimap=(true|false)$') {
        throw 'Invalid or duplicate window mode.'
    }
    $hiddenWindow = $Matches[1] -eq 'true'
    $mapEnabled = $Matches[2] -eq 'true'
}
if ($PSCmdlet.ParameterSetName -eq 'Measure' -and
    (!$labels.Count -or $hiddenWindow -ne [bool]$Hidden -or $mapEnabled -eq [bool]$NoMinimap)) {
    throw 'Measured window mode differs from request.'
}
if ($lines -match '^single_scene=') { throw 'Expected a full tour, received a single scene.' }
# 有总帧数还不够，逐个核对主图和子图记录，防止中断、重复拼接或截断日志造成误报。
$scenes = @($lines -match '^workflow=')
$frames = @($lines -match '^probe:')
$totals = @($lines -match '^tour ')
$meter = @($lines -match '^samples=')
if ($totals.Count -ne 1 -or $totals[0] -notmatch '^tour files=(\d+) graphs=(\d+)$') {
    throw 'Missing or duplicate tour summary.'
}
$fileCount = [int]$Matches[1]
$graphCount = [int]$Matches[2]
if (!$graphCount -or $graphCount -ne $scenes.Count -or $graphCount -ne $frames.Count) {
    throw 'Missing graph records.'
}
# 按图校验顺序，不能只数计时行。若中间一张缺行、另一张有两行，
# 将两个列表按下标拼接会把某张图上的慢帧记到相邻画布上。
if ($Stages) {
    $events = @($lines -match '^(workflow=|ui=|probe:|buffer_acquire=|slowest_1pct_mean_ms |multiline_ms )')
    # 新版多出窗口耗时细分。旧版只提供总的 Present，不能据此猜测 DXGI 开销。
    $stride = if ($events -match '^buffer_acquire=') { 4 } else { 3 }
    # 新版在原始 UI 记录前输出两行。它们必须成对出现，每张图都要有。
    $hasTail = [bool]($events -match '^(slowest_1pct_mean_ms |multiline_ms )')
    if ($hasTail) { $stride += 2 }
    if ($events.Count -ne $stride * $graphCount) { throw 'Missing or duplicate stage records.' }
    $fields = [ordered]@{
        ui = 'Ui'; tessellate = 'Tessellate'; raster = 'Raster'
        composite = 'Composite'; present = 'Present'; pack_after_blit = 'PackAfterBlit'
    }
    if ($events -match '^buffer_acquire=') {
        $fields['buffer_acquire'] = 'Acquire'
        $fields['submit'] = 'Submit'
        $fields['gpu_query'] = 'GpuQuery'
    }
}
$seenFiles = 0
$nextSub = 0
$records = for ($i = 0; $i -lt $graphCount; $i++) {
    if ($scenes[$i] -notmatch '^workflow=(\d+) scope=(root|\d+) nodes=(\d+) links=(\d+) groups=(\d+)$') {
        throw 'Invalid graph record.'
    }
    $scene = $Matches
    if ($scene[2] -eq 'root') {
        $seenFiles++
        $nextSub = 0
    } elseif (!$seenFiles -or [int]$scene[2] -ne $nextSub) {
        throw 'Invalid subgraph sequence.'
    } else { $nextSub++ }
    if ([int]$scene[1] -ne $seenFiles) { throw 'Invalid workflow sequence.' }
    if ($frames[$i] -notmatch '^probe: (\d+) frames in ([\d.]+)s size=(\d+x\d+) fps=([\d.]+) p50_ms=([\d.]+) p95_ms=([\d.]+) p99_ms=([\d.]+)$') {
        throw 'Invalid timing record.'
    }
    if ([int]$Matches[1] -lt 2 -or [double]$Matches[2] -lt 7) { throw 'Insufficient frames or duration.' }
    $record = [ordered]@{
        Hidden = $hiddenWindow; Minimap = $mapEnabled
        File = $seenFiles; Scope = $scene[2]; Nodes = [int]$scene[3]; Links = [int]$scene[4]
        Groups = [int]$scene[5]; Frames = [int]$Matches[1]; Size = $Matches[3]
        Fps = [double]$Matches[4]; P50ms = [double]$Matches[5]
        P95ms = [double]$Matches[6]; P99ms = [double]$Matches[7]
    }
    if ($Stages) {
        $start = $stride * $i
        if ($events[$start] -ne $scenes[$i] -or $events[$start + $stride - 1] -ne $frames[$i]) {
            throw 'Out-of-order stage records.'
        }
        if ($hasTail) {
            # 首帧没有间隔。最慢 1% 是同一批帧的平均值，不能和各阶段 P99 混用。
            $slow = $events[$start + 1] -split ' '
            $parts = 'gap','ui','multiline','tessellate','raster','acquire','present','submit','query','outside'
            if ($slow.Count -ne $parts.Count + 2 -or $slow[0] -ne 'slowest_1pct_mean_ms' -or
                $slow[1] -notmatch '^n=(\d+)$' -or [int]$Matches[1] -ne [math]::Ceiling(($record.Frames - 1) / 100)) {
                throw 'Invalid slow frame count.'
            }
            $record['SlowFrames'] = [int]$Matches[1]
            for ($j = 0; $j -lt $parts.Count; $j++) {
                $part = $parts[$j]
                # outside 是两个计时器的差值，计时精度可引入微小负值。
                $number = if ($part -eq 'outside') { '(-?\d+\.\d+)' } else { '(\d+\.\d+)' }
                if ($slow[$j + 2] -notmatch ('^' + $part + '=' + $number + '$')) {
                    throw "Invalid slow frame timing for $part."
                }
                $record['Slow' + $part.Substring(0,1).ToUpperInvariant() + $part.Substring(1) + 'MeanMs'] = [double]$Matches[1]
            }
            if ($events[$start + 2] -notmatch '^multiline_ms p50=(\d+\.\d+) p95=(\d+\.\d+) p99=(\d+\.\d+)$' -or
                [double]$Matches[1] -gt [double]$Matches[2] -or [double]$Matches[2] -gt [double]$Matches[3]) {
                throw 'Invalid multiline percentiles.'
            }
            $record['MultilineP50ms'] = [double]$Matches[1]
            $record['MultilineP95ms'] = [double]$Matches[2]
            $record['MultilineP99ms'] = [double]$Matches[3]
            $start += 2
        }
        $values = $events[$start + 1] -split ' '
        if ($fields.Contains('buffer_acquire')) {
            if ($values.Count -ne 8 -or $values[-2] -ne 'ms' -or $values[-1] -ne '(p50/p95)') {
                throw 'Invalid primary stage count or units.'
            }
            $values = $values[0..5] + ($events[$start + 2] -split ' ')
        }
        if ($values.Count -ne $fields.Count + 2 -or $values[-2] -ne 'ms' -or $values[-1] -ne '(p50/p95)') {
            throw 'Invalid stage count or units.'
        }
        $j = 0
        foreach ($name in $fields.Keys) {
            if ($values[$j] -notmatch ('^' + $name + '=(\d+\.\d+)/(\d+\.\d+)$')) {
                throw "Invalid timing for $name."
            }
            $median = [double]$Matches[1]
            $tail = [double]$Matches[2]
            if ($median -gt $tail) { throw "Inconsistent percentiles for $name." }
            # 各项独立取分位数。后合成打包已包含在 Present，不能再加一次。
            $record[$fields[$name] + 'P50ms'] = $median
            $record[$fields[$name] + 'P95ms'] = $tail
            $j++
        }
    }
    [pscustomobject]$record
}
$total = ($records | Measure-Object -Property Frames -Sum).Sum
if ($fileCount -ne $seenFiles -or ($PSCmdlet.ParameterSetName -eq 'Measure' -and $fileCount -ne $before.Count)) {
    throw 'Inconsistent workflow count.'
}
if ($meter.Count -ne 1 -or $meter[0] -ne "samples=$total peak_local_bytes=0 peak_nonlocal_bytes=0") {
    throw 'Missing samples or nonzero VRAM.'
}
Write-Verbose $meter[0]
if ($lines -contains 'source_digests=unchanged') { Write-Verbose 'Source digests checked.' }
$records
