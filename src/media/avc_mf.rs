//! Windows 自带的 H.264 软件变换，只处理进程内的压缩包和 I420 内存。
//! 不创建 Source Reader、渲染器、D3D 设备或设备管理器。所有 COM 对象均在
//! 同一个解码线程创建、使用和释放。系统缺少媒体组件时由调用方退回 OpenH264。
use anyhow::{Context, Result, ensure};
use std::{ffi::c_void, mem::ManuallyDrop, ptr, sync::OnceLock};
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::*},
    core::{HRESULT, Interface},
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type CreateBuffer = unsafe extern "system" fn(u32, u32, *mut *mut c_void) -> HRESULT;
struct Platform {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    media_type: Create,
    sample: Create,
    buffer: CreateBuffer,
}

fn platform() -> Result<&'static Platform> {
    // DLL 引用与函数指针同寿命，进程内只加载一次。只在系统目录解析，避免
    // 工作流目录内的同名文件影响程序。动态导入也让 Windows N 可以照常启动。
    static API: OnceLock<Option<Platform>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let module = LoadLibraryExW(
            windows_sys::w!("mfplat.dll"),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return None;
        }
        // SAFETY: 导出名和 ABI 与 windows 绑定中对应的 mfplat 函数完全一致。
        macro_rules! symbol {
            ($name:literal, $ty:ty) => {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(GetProcAddress(
                    module,
                    $name.as_ptr().cast(),
                )?)
            };
        }
        Some(Platform {
            startup: symbol!(c"MFStartup", unsafe extern "system" fn(u32, u32) -> HRESULT),
            shutdown: symbol!(c"MFShutdown", unsafe extern "system" fn() -> HRESULT),
            media_type: symbol!(c"MFCreateMediaType", Create),
            sample: symbol!(c"MFCreateSample", Create),
            buffer: symbol!(c"MFCreateAlignedMemoryBuffer", CreateBuffer),
        })
    })
    .as_ref()
    .context("系统缺少 Media Foundation")
}

impl Platform {
    // SAFETY: 调用处必须使接口 T 与工厂函数的返回类型匹配。成功的 out
    // 参数持有一个引用，from_raw 接管该引用，失败时绝不构造空的 COM 对象。
    unsafe fn create<T: Interface>(
        &self,
        f: impl FnOnce(*mut *mut c_void) -> HRESULT,
    ) -> Result<T> {
        let mut raw = ptr::null_mut();
        f(&mut raw).ok()?;
        ensure!(!raw.is_null(), "系统解码组件未返回对象");
        Ok(unsafe { T::from_raw(raw) })
    }
    fn sample(&self, size: u32, alignment: u32) -> Result<(IMFSample, IMFMediaBuffer)> {
        unsafe {
            let sample: IMFSample = self.create(|out| (self.sample)(out))?;
            let buffer: IMFMediaBuffer = self.create(|out| (self.buffer)(size, alignment, out))?;
            sample.AddBuffer(&buffer)?;
            Ok((sample, buffer))
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct Session(&'static Platform);
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.0.shutdown)();
        }
    }
}

struct Lock<'a>(&'a IMFMediaBuffer);
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Unlock();
        }
    }
}

/// 持有一个可复用的输出样本。只有调用方提供样本的同步变换才允许进入此路径。
/// 字段按声明顺序析构，平台关停前先释放所有媒体对象。
pub(super) struct Software {
    transform: IMFTransform,
    output: IMFSample,
    buffer: IMFMediaBuffer,
    size: [usize; 2],
    session: Session,
    _apartment: Apartment,
}

fn packed([w, h]: [usize; 2]) -> u64 {
    ((w as u64) << 32) | h as u64
}

fn output(
    api: &Platform,
    transform: &IMFTransform,
    size: [usize; 2],
) -> Result<(IMFSample, IMFMediaBuffer)> {
    // 仅消费连续的 Y/U/V 平面，不能把 NV12 的交错色度或额外的对齐行当作 I420。
    unsafe {
        for index in 0..32 {
            let ty = transform.GetOutputAvailableType(0, index)?;
            let format = ty.GetGUID(&MF_MT_SUBTYPE)?;
            if format != MFVideoFormat_I420 && format != MFVideoFormat_IYUV {
                continue;
            }
            ensure!(
                ty.GetUINT64(&MF_MT_FRAME_SIZE)? == packed(size),
                "解码尺寸变化"
            );
            let stride = ty
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .unwrap_or(size[0] as u32);
            ensure!(stride as usize == size[0], "非连续 I420 行");
            transform.SetOutputType(0, &ty, 0)?;
            let info = transform.GetOutputStreamInfo(0)?;
            ensure!(
                info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0,
                "解码器需要自有样本"
            );
            ensure!(
                (size[0] * size[1] * 3 / 2..=size[0] * size[1] * 2)
                    .contains(&(info.cbSize as usize)),
                "I420 缓冲区布局不匹配 {info:?} stride={stride}"
            );
            return api.sample(info.cbSize, info.cbAlignment);
        }
    }
    anyhow::bail!("解码器不支持连续 I420")
}

impl Software {
    pub(super) fn open(size: [usize; 2], fps: f64) -> Result<Self> {
        let api = platform()?;
        // SAFETY: 每次成功的初始化都有对应的守卫。后续任一操作失败时，
        // 局部变量按相反顺序销毁，构造完成后由结构体保证相同的清理顺序。
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let apartment = Apartment;
            (api.startup)(MF_VERSION, MFSTARTUP_LITE).ok()?;
            let session = Session(api);
            let transform: IMFTransform =
                CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            // 直接实例化系统同步软件变换，不枚举硬件变换，也不发送 SET_D3D_MANAGER。
            let input: IMFMediaType = api.create(|out| (api.media_type)(out))?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, packed(size))?;
            input.SetUINT64(
                &MF_MT_FRAME_RATE,
                packed([(fps * 1000.).round() as usize, 1000]),
            )?;
            input.SetUINT32(
                &MF_MT_INTERLACE_MODE,
                MFVideoInterlace_MixedInterlaceOrProgressive.0 as u32,
            )?;
            transform.SetInputType(0, &input, 0)?;
            let (sample, buffer) = output(api, &transform, size)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                transform,
                output: sample,
                buffer,
                size,
                session,
                _apartment: apartment,
            })
        }
    }

    /// 输入使用 Annex B，调用完成后即可重用压缩包。传入 None 时排空重排队列。
    /// 回调只能在锁内借用输出平面，返回 false 立即停止，不再触发下一次解码。
    pub(super) fn feed(
        &mut self,
        packet: Option<(&[u8], i64, i64)>,
        mut present: impl FnMut(i64, &[u8]) -> Result<bool>,
    ) -> Result<bool> {
        // SAFETY: 读写前核对容量，锁的守卫覆盖所有指针访问，样本引用由 COM 维护。
        unsafe {
            if let Some((bytes, pts, duration)) = packet {
                let n = u32::try_from(bytes.len())?;
                let (sample, buffer) = self.session.0.sample(n, 0)?;
                {
                    let mut dst = ptr::null_mut();
                    let mut capacity = 0;
                    buffer.Lock(&mut dst, Some(&mut capacity), None)?;
                    let _lock = Lock(&buffer);
                    ensure!(!dst.is_null() && n <= capacity, "无效的压缩包缓冲区");
                    ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
                }
                buffer.SetCurrentLength(n)?;
                sample.SetSampleTime(pts)?;
                sample.SetSampleDuration(duration)?;
                self.transform.ProcessInput(0, &sample, 0)?;
            } else {
                self.transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
                self.transform
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
            }
            let mut changes = 0;
            loop {
                self.buffer.SetCurrentLength(0)?;
                let mut out = MFT_OUTPUT_DATA_BUFFER {
                    pSample: ManuallyDrop::new(Some(self.output.clone())),
                    ..Default::default()
                };
                let result =
                    self.transform
                        .ProcessOutput(0, std::slice::from_mut(&mut out), &mut 0);
                // windows 绑定的两个字段是 ManuallyDrop，在包括错误返回的所有路径释放。
                ManuallyDrop::drop(&mut out.pEvents);
                ManuallyDrop::drop(&mut out.pSample);
                match result {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(true),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE && changes < 2 => {
                        (self.output, self.buffer) =
                            output(self.session.0, &self.transform, self.size)?;
                        changes += 1;
                        continue;
                    }
                    other => other?,
                }
                let pts = self.output.GetSampleTime()?;
                let mut src = ptr::null_mut();
                let mut n = 0;
                self.buffer.Lock(&mut src, None, Some(&mut n))?;
                let _lock = Lock(&self.buffer);
                ensure!(
                    !src.is_null() && n as usize == self.size[0] * self.size[1] * 3 / 2,
                    "输出平面长度不匹配 {n}"
                );
                if !present(pts, std::slice::from_raw_parts(src, n as usize))? {
                    return Ok(false);
                }
            }
        }
    }
}
