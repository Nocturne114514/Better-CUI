//! 仅用于 Windows 诊断构建。枚举硬件适配器但不创建设备或交换链。
//! 对每个独立适配器的节点 0 读取当前进程的 local/non-local usage；
//! 不涵盖链接多 GPU 的附加节点，也不包含桌面合成器或 Python 后端进程。
use anyhow::{Result, ensure};
use std::os::windows::io::AsRawHandle;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::HANDLE;
use windows::{Win32::Graphics::Dxgi::*, core::Interface};

/// 与一个实际的 FFmpeg 管道同寿命，重新启动即重置。Windows 可以很快复用 PID，
/// 不能把旧解码器的首次成功或退出状态继承给新进程。
#[derive(Default, PartialEq, Eq)]
pub enum DecoderState {
    #[default]
    New,
    Starting,
    Active,
    Terminating,
}
pub type Decoder<'a> = (&'a mut std::process::Child, &'a mut DecoderState);

pub struct Meter {
    decoder_samples: usize,
    decoder_peak: [u64; 2],
    // 一轮中先读到非零，随后另一适配器进入退出期时也必须拒绝验收。
    // 不把这种局部读数混入完整样本的峰值。
    saw_usage: bool,
    // 只有兼容解码器启用时才打开适配器句柄，不为 CPU 原生路径创建设备。
    decoder_adapters: Vec<Adapter>,
    missing: usize,
    decoder_streams: usize,
    terminating: usize,
    starting: usize,
    pending_start: bool,
    adapters: Vec<IDXGIAdapter3>,
    peak: [u64; 2],
    count: u64,
}
impl Meter {
    pub fn new() -> Result<Self> {
        // SAFETY: 工厂和接口由 windows crate 管理。仅在创建它们的 UI 线程调用。
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let mut adapters = vec![];
        let mut seen = std::collections::HashSet::new();
        for i in 0.. {
            // SAFETY: 超过最后一个索引时 DXGI 返回 NOT_FOUND，其他错误向上传递。
            let a = match unsafe { factory.EnumAdapters1(i) } {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e.into()),
            };
            // SAFETY: a 是刚刚枚举得到的有效 COM 接口。
            let info = unsafe { a.GetDesc1()? };
            if info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                && seen.insert((info.AdapterLuid.HighPart, info.AdapterLuid.LowPart))
            {
                println!(
                    "adapter={}",
                    String::from_utf16_lossy(&info.Description).trim_end_matches('\0')
                );
                adapters.push(a.cast()?);
            }
        }
        ensure!(!adapters.is_empty(), "没有可测量的硬件适配器");
        Ok(Self {
            adapters,
            decoder_samples: 0,
            decoder_peak: [0, 0],
            saw_usage: false,
            decoder_adapters: vec![],
            missing: 0,
            decoder_streams: 0,
            terminating: 0,
            starting: 0,
            pending_start: false,
            peak: [0, 0],
            count: 0,
        })
    }
    pub fn sample(&mut self) -> Result<()> {
        for (i, group) in [
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
            DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
        ]
        .into_iter()
        .enumerate()
        {
            let mut total = 0;
            for a in &self.adapters {
                let mut stats = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                // SAFETY: 输出指针在同步调用期间有效。失败即退出，不把缺失样本算成零。
                unsafe {
                    a.QueryVideoMemoryInfo(0, group, &mut stats)?;
                }
                total += stats.CurrentUsage;
            }
            self.peak[i] = self.peak[i].max(total);
        }
        self.count += 1;
        Ok(())
    }
    /// 单帧 FFmpeg 可能比 WDDM 的首次打开更快结束。已知要启动子进程的
    /// 测试可以提前打开适配器，交互窗口则继续在首次兼容播放时按需初始化。
    pub fn prepare_decoder(&mut self) -> Result<()> {
        if self.decoder_adapters.is_empty() {
            self.decoder_adapters = self
                .adapters
                .iter()
                .map(Adapter::open)
                .collect::<Result<_>>()?;
        }
        Ok(())
    }
    /// 按子进程句柄查询与 DXGI 相同的两个内存组。整轮必须覆盖全部适配器，
    /// 启动和退出期单独记录，不参与峰值统计。活跃期任何缺测都阻止验收。
    pub fn sample_decoder(
        &mut self,
        (child, state): Decoder<'_>,
        before_first_frame: bool,
    ) -> Result<()> {
        use DecoderState::*;
        ensure!(
            !self.pending_start || *state == Starting,
            "上一解码进程在有效采样前退出"
        );
        // 内核已明确通知该进程正在终止。缓冲帧仍可送达，但此时不能再用
        // 部分销毁的 WDDM 上下文查询显存。未拿到完整样本的进程无法进入此状态。
        if *state == Terminating {
            return Ok(());
        }
        self.prepare_decoder()?;
        let mut usage = [0u64; 2];
        for adapter in &self.decoder_adapters {
            for (i, group) in [
                D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL,
                D3DKMT_MEMORY_SEGMENT_GROUP_NON_LOCAL,
            ]
            .into_iter()
            .enumerate()
            {
                let mut q = D3DKMT_QUERYVIDEOMEMORYINFO {
                    hProcess: HANDLE(child.as_raw_handle()),
                    hAdapter: adapter.0,
                    MemorySegmentGroup: group,
                    CurrentUsage: u64::MAX,
                    ..Default::default()
                };
                // SAFETY: Child 与 Adapter 持有的句柄在同步调用期间存活；
                // 查询结构归当前线程独占，适配器物理节点为 0。
                let status = unsafe { D3DKMTQueryVideoMemoryInfo(&raw mut q) };
                // 刚创建进程时可能尚未登记到 WDDM。仅首帧前且从未成功的
                // PID 可暂记为启动期；若没有后续有效采样，该轮仍会失败。
                if before_first_frame
                    && matches!(*state, New | Starting)
                    && status == windows::Win32::Foundation::STATUS_INVALID_PARAMETER
                {
                    *state = Starting;
                    self.pending_start = true;
                    self.starting += 1;
                    return Ok(());
                }
                // 子进程可能在 try_wait 和第二组查询之间结束。Windows 有时
                // 先移除适配器关联，再给进程句柄发终止信号。仅在已测过该进程、
                // 读数失败时，检查驱动状态和进程句柄。管道的读线程可能仍在处理
                // 缓冲区，不能靠它是否已交付首帧判断生产者还在不在。未确认退出、
                // 查询恢复或此前从未拿到完整读数时，仍不得把本次计为有效样本。
                use windows::Win32::Foundation::{
                    STATUS_DEVICE_REMOVED, STATUS_INVALID_PARAMETER, STATUS_PROCESS_IS_TERMINATING,
                };
                if *state == Active
                    && (status == STATUS_PROCESS_IS_TERMINATING
                        || (matches!(status, STATUS_INVALID_PARAMETER | STATUS_DEVICE_REMOVED)
                            && confirmed_exit(child, &mut q)?))
                {
                    *state = Terminating;
                    self.terminating += 1;
                    return Ok(());
                }
                if !status.is_ok() || q.CurrentUsage == u64::MAX {
                    self.missing += 1;
                    if self.missing == 1 {
                        println!(
                            "decoder_query_error={status:?} group={i} before_first_frame={before_first_frame} valid={}",
                            self.decoder_samples
                        );
                    }
                    return Ok(());
                }
                self.saw_usage |= q.CurrentUsage != 0;
                usage[i] = usage[i].saturating_add(q.CurrentUsage);
            }
        }
        for (peak, bytes) in self.decoder_peak.iter_mut().zip(usage) {
            *peak = (*peak).max(bytes);
        }
        self.pending_start = false;
        if *state != Active {
            *state = Active;
            self.decoder_streams += 1;
        }
        self.decoder_samples += 1;
        Ok(())
    }
    /// 比普通纯画布回放多一项要求。报告先检查采到的每个解码进程，
    /// 显式要求外部播放的回放再确认实际观察到了至少一个有效样本。
    pub fn require_decoder_samples(&self) -> Result<()> {
        ensure!(
            self.decoder_samples > 0,
            "未在播放期间采到 FFmpeg 显存，不能判为零"
        );
        Ok(())
    }
    pub fn report(&self) -> Result<()> {
        self.report_with_prefix("")
    }

    /// 容器、首帧、波形及音频播放各用独立计数器和字段名。保留主窗口原有的报告格式，
    /// 防止旧统计脚本把启动采样加进播放次数或用首帧结果替代播放。
    pub fn report_startup(&self, stage: &str) -> Result<()> {
        self.report_with_prefix(&format!("{stage}_"))?;
        ensure!(
            self.decoder_samples > 0 && self.decoder_streams == 1,
            "{stage} 未获得独立的子进程显存样本"
        );
        Ok(())
    }

    fn report_with_prefix(&self, prefix: &str) -> Result<()> {
        println!(
            "{prefix}samples={} peak_local_bytes={} peak_nonlocal_bytes={}",
            self.count, self.peak[0], self.peak[1]
        );
        if self.decoder_samples + self.missing + self.terminating + self.starting > 0 {
            println!(
                "{prefix}decoder_streams={} terminating_skipped={} starting_unavailable={}",
                self.decoder_streams, self.terminating, self.starting
            );
            println!(
                "{prefix}decoder_samples={} missing={} decoder_peak_local_bytes={:?} decoder_peak_nonlocal_bytes={:?}",
                self.decoder_samples,
                self.missing,
                (self.decoder_samples > 0).then_some(self.decoder_peak[0]),
                (self.decoder_samples > 0).then_some(self.decoder_peak[1])
            );
            if self.saw_usage && self.decoder_peak == [0, 0] {
                println!("{prefix}partial_nonzero_usage=true");
            }
            ensure!(
                !self.pending_start
                    && self.decoder_samples > 0
                    && self.missing == 0
                    && !self.saw_usage
                    && self.decoder_peak == [0, 0],
                "外部解码工具显存未通过验收"
            );
        }
        ensure!(
            self.count > 0 && self.peak == [0, 0],
            "未满足进程显存验收条件"
        );
        Ok(())
    }
}

/// 仅在已拿到过完整样本的解码器遇到退出期常见错误时使用。在一个 60 Hz 帧的
/// 时间内复核同一个进程和适配器。若读取恢复，先前缺测仍是错误，不能用新值
/// 覆盖。需系统确认退出或明确报告正在终止，超时仍按缺测处理。
fn confirmed_exit(
    child: &mut std::process::Child,
    query: &mut D3DKMT_QUERYVIDEOMEMORYINFO,
) -> Result<bool> {
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{
        STATUS_DEVICE_REMOVED, STATUS_INVALID_PARAMETER, STATUS_PROCESS_IS_TERMINATING,
    };
    let until = Instant::now() + Duration::from_millis(16);
    loop {
        if child.try_wait()?.is_some() {
            return Ok(true);
        }
        if Instant::now() >= until {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(1));
        // SAFETY: 调用方持有 Child 和适配器，原始结构的输入字段保持不变。
        // 只复核退出状态，绝不把重试结果计入任何有效样本或峰值。
        let status = unsafe { D3DKMTQueryVideoMemoryInfo(query) };
        if status == STATUS_PROCESS_IS_TERMINATING {
            return Ok(true);
        }
        if !matches!(status, STATUS_INVALID_PARAMETER | STATUS_DEVICE_REMOVED) {
            return Ok(false);
        }
    }
}

/// WDDM 适配器与 DXGI 按 LUID 一一对应，生命周期覆盖多轮播放和子进程切换。
struct Adapter(u32);
impl Adapter {
    fn open(adapter: &IDXGIAdapter3) -> Result<Self> {
        // SAFETY: 借用有效的 COM 接口，打开成功后由 Drop 唯一负责关闭句柄。
        let mut params = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: unsafe { adapter.GetDesc1()? }.AdapterLuid,
            ..Default::default()
        };
        unsafe { D3DKMTOpenAdapterFromLuid(&raw mut params).ok()? };
        Ok(Self(params.hAdapter))
    }
}
impl Drop for Adapter {
    fn drop(&mut self) {
        // SAFETY: 仅在成功打开适配器后构造，清理时不再有进行中的同步查询。
        let params = D3DKMT_CLOSEADAPTER { hAdapter: self.0 };
        let _ = unsafe { D3DKMTCloseAdapter(&raw const params) };
    }
}

/// 正对照在独立子进程中分配 32 MiB，并等待父进程完成查询。没有运行模型。
/// 读数含 CUDA 上下文，多个逻辑适配器可能对应同一物理设备，仅验证能检出非零值。
/// Windows 虚拟环境的 python.exe 可能是启动器，使用实际解释器并核对分配进程 PID。
#[cfg(test)]
#[test]
#[ignore = "仅用于含 CUDA PyTorch 的 Windows 诊断环境"]
fn decoder_memory_positive_control() -> Result<()> {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    let mut meter = Meter::new()?;
    let mut child =
        Command::new(std::env::var_os("BETTER_CUI_CUDA_PYTHON").unwrap_or_else(|| "python".into()))
            .args([
                "-s",
                "-c",
                r#"
import os, sys, torch
x = torch.ones(32*1024**2, device='cuda', dtype=torch.uint8)
torch.cuda.synchronize()
print(os.getpid(), flush=True)
sys.stdin.read(1)
"#,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
    let mut line = String::new();
    let read = BufReader::new(child.stdout.take().unwrap()).read_line(&mut line);
    let sample = meter.sample_decoder((&mut child, &mut DecoderState::New), false);
    drop(child.stdin.take());
    let result = child.wait()?;
    read?;
    sample?;
    ensure!(
        result.success() && line.trim().parse::<u32>() == Ok(child.id()),
        "CUDA 对照进程失败或 PID 与启动器不同"
    );
    println!(
        "positive_control_bytes=33554432 observed={:?} samples={} missing={}",
        meter.decoder_peak, meter.decoder_samples, meter.missing
    );
    ensure!(
        meter.decoder_samples == 1
            && meter.missing == 0
            && meter.decoder_peak.iter().any(|&v| v >= 33554432),
        "未读到显存分配"
    );
    Ok(())
}
