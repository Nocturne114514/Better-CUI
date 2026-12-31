# 单独测量本机普通发行版的 CPU 时间和工作集。只打开离线 JSON，不连接后端。
# 缺省输入与 --stress 1000 --crossings 一致。不要同时运行其他压测或手动操作测试窗口。
[CmdletBinding()]
param(
    [string]$Workflow,
    [int]$Seconds = 12
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or $Seconds -lt 2 -or $Seconds -gt 300) {
    throw 'Run on Windows and choose 2 to 300 idle seconds.'
}

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target/release/Better-CUI.exe'
if (!(Test-Path -LiteralPath $exe)) { throw 'Run cargo build --release --locked first.' }
$tempGraph = Join-Path $root ("target/profile-{0}.json" -f [guid]::NewGuid())
$generated = !$Workflow
try {
    if ($generated) {
        & $exe --stress 1000 --crossings --stress-json $tempGraph
        if ($LASTEXITCODE) { throw 'Could not build test graph.' }
        $Workflow = $tempGraph
    }
    $file = Get-Item -LiteralPath $Workflow
    if ($file.Extension -ne '.json') { throw 'Expected a workflow JSON file.' }

    foreach ($mode in 'idle', 'motion') {
        $arguments = @('"' + $file.FullName + '"')
        if ($mode -eq 'motion') { $arguments += '--probe' }
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $app = Start-Process -FilePath $exe -ArgumentList $arguments -PassThru -WindowStyle Hidden
        try {
            if ($mode -eq 'idle') {
                # 排除字体加载、首次布局和窗口动画。总工作集峰值仍覆盖启动过程。
                Start-Sleep -Seconds 3
                $app.Refresh()
                if ($app.HasExited) { throw 'Window exited before sampling.' }
                $start = $app.TotalProcessorTime.TotalSeconds
                $watch.Restart()
            } else {
                $start = 0
            }
            $peak = 0L
            $private = 0L
            $cpu = $start
            do {
                $app.Refresh()
                if ($app.HasExited) { break }
                $cpu = $app.TotalProcessorTime.TotalSeconds
                $peak = [Math]::Max($peak, $app.PeakWorkingSet64)
                $private = [Math]::Max($private, $app.PrivateMemorySize64)
                Start-Sleep -Milliseconds 100
            } while (($mode -eq 'motion' -and $watch.Elapsed.TotalSeconds -lt 30) -or
                     ($mode -eq 'idle' -and $watch.Elapsed.TotalSeconds -lt $Seconds))
            $wall = $watch.Elapsed.TotalSeconds
            if (($mode -eq 'motion' -and (!$app.HasExited -or $app.ExitCode -ne 0)) -or
                ($mode -eq 'idle' -and $app.HasExited)) { throw 'Invalid measurement.' }

            # 单核等价值可大于 100%。采样步长 100 ms，不包含退出前的最后一小段 CPU 时间。
            '{0} wall_s={1:F2} cpu_s={2:F3} single_core_pct={3:F2} ws_peak_MiB={4:F1} private_max_MiB={5:F1}' -f
                $mode, $wall, ($cpu-$start), (100*($cpu-$start)/$wall), ($peak/1MB), ($private/1MB)
        } finally {
            # 仅请求关闭自己创建的窗口，保留用户误操作后应用的未保存确认。
            if (!$app.HasExited) {
                if (!$app.CloseMainWindow() -or !$app.WaitForExit(5000)) {
                    Write-Warning "Test window $($app.Id) remains open."
                }
            }
            $app.Dispose()
        }
    }
} finally {
    if ($generated -and (Test-Path -LiteralPath $tempGraph)) {
        Remove-Item -LiteralPath $tempGraph
    }
}

