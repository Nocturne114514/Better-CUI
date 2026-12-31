//! SystemNotification 仅响应本窗口提交的执行事件。执行历史用来补发连接中断
//! 时错过的消息，主动浏览历史不会重新弹出通知。
use crate::{
    backend::Event,
    filename::NOTIFY,
    graph::{list, text},
};
use serde_json::Value as V;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

/// 同时兼容插件的单值和 INPUT_IS_LIST 回执。任务之间绝不共享去重表。
#[derive(Default)]
pub(crate) struct Delivery {
    seen: HashSet<String>,
    pending: Vec<String>,
    since: Option<Instant>,
}

fn first(v: &V) -> &V {
    list(v).first().unwrap_or(v)
}

impl Delivery {
    pub fn output(&mut self, api: &V, id: &str, out: &V, send: &mut impl FnMut(Event)) {
        if api[id]["class_type"] != NOTIFY {
            return;
        }
        let mode = text(first(&out["mode"]));
        let Some(message) = first(&out["message"]).as_str() else {
            return;
        };
        if !matches!(mode, "always" | "on empty queue") || !self.seen.insert(id.to_owned()) {
            return;
        }
        // 控制执行事件和屏幕文本的大小。按字符截断，保留中文与代理对。
        let body: String = message.chars().take(1024).collect();
        if mode == "always" {
            send(Event::Notification(body));
        } else {
            self.pending.push(body);
            self.since = Some(Instant::now());
        }
    }
    /// 原版给队列 500 ms 更新时间。只在任务结束后读取一次全局剩余数，
    /// 不把本窗口的最后一个任务误判为整个后端空闲。查询失败不影响出图。
    pub fn finish(self, empty: impl FnOnce() -> bool, send: &mut impl FnMut(Event)) {
        if let Some(t) = self.since {
            std::thread::sleep(Duration::from_millis(500).saturating_sub(t.elapsed()));
            if empty() {
                for body in self.pending {
                    send(Event::Notification(body))
                }
            }
        }
    }
}

/// 无需依赖系统通知是否被静音。短暂保留最近几条可关闭的通知，避免任务
/// 完成事件刷新状态栏后用户错过消息。离屏渲染不会触发桌面通知。
#[derive(Default)]
pub struct Alerts {
    recent: std::collections::VecDeque<(Instant, String)>,
    outgoing: Vec<String>,
}

impl Alerts {
    pub fn push(&mut self, body: String) {
        if self.recent.len() >= 3 {
            self.recent.pop_front();
        }
        self.recent.push_back((Instant::now(), body.clone()));
        self.outgoing.push(body);
    }
    pub fn show(&mut self, ctx: &egui::Context) {
        const TTL: Duration = Duration::from_secs(8);
        self.recent.retain(|(time, _)| time.elapsed() < TTL);
        if self.recent.is_empty() {
            return;
        }
        let mut closed = None;
        egui::Area::new(egui::Id::unique("workflow notifications"))
            .order(egui::Order::Tooltip)
            .movable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16., -46.])
            .show(ctx, |ui| {
                for (i, (time, body)) in self.recent.iter().enumerate() {
                    ctx.request_repaint_after(TTL.saturating_sub(time.elapsed()));
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_width(288.);
                        ui.horizontal(|ui| {
                            ui.colored_label(egui::Color32::from_rgb(122, 216, 187), "●  ComfyUI");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("关闭").clicked() {
                                        closed = Some(i)
                                    }
                                },
                            );
                        });
                        ui.add(egui::Label::new(body).truncate())
                            .on_hover_text(body);
                    });
                }
            });
        if let Some(i) = closed {
            self.recent.remove(i);
        }
    }
    pub fn silence_desktop(&mut self) {
        self.outgoing.clear();
    }
    pub fn dispatch(&mut self, win: &winit::window::Window) {
        for body in self.outgoing.drain(..) {
            #[cfg(all(windows, target_pointer_width = "64"))]
            if desktop::show(win, Some(&body)) {
                continue;
            }
            let _ = body;
            win.request_user_attention(Some(winit::window::UserAttentionType::Informational));
        }
    }
}

#[cfg(all(windows, target_pointer_width = "64"))]
pub mod desktop {
    use windows_sys::Win32::UI::{
        Shell::*,
        WindowsAndMessaging::{IDI_APPLICATION, LoadIconW},
    };
    use winit::{
        raw_window_handle::{HasWindowHandle, RawWindowHandle},
        window::Window,
    };

    /// Win32 固定容量数组必须以零终止，不能从补充平面字符中间切断。
    fn wide<const N: usize>(text: &str) -> [u16; N] {
        let mut data = [0; N];
        let mut at = 0;
        for c in text.chars().take_while(|c| *c != '\0') {
            if at + c.len_utf16() >= N {
                break;
            }
            at += c.encode_utf16(&mut data[at..]).len()
        }
        data
    }
    /// 使用窗口自己的图标编号。通知只传静态文本，关闭窗口时移除，尊重勿扰。
    pub fn show(win: &Window, body: Option<&str>) -> bool {
        let Ok(handle) = win.window_handle() else {
            return false;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return false;
        };
        let mut icon = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: handle.hwnd.get() as _,
            uID: 1,
            ..Default::default()
        };
        // SAFETY: UI 线程持有存活的 winit 窗口，结构体在同步调用期间有效。
        // LoadIconW 返回系统共享图标，不能在此处销毁。Explorer 重启后重建项。
        unsafe {
            let Some(body) = body else {
                return Shell_NotifyIconW(NIM_DELETE, &icon) != 0;
            };
            icon.uFlags = NIF_INFO;
            icon.szInfoTitle = wide("ComfyUI");
            icon.szInfo = wide(body);
            icon.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
            if Shell_NotifyIconW(NIM_MODIFY, &icon) != 0 {
                return true;
            }
            icon.uFlags |= NIF_ICON | NIF_TIP;
            icon.szTip = wide("Better-CUI");
            icon.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
            Shell_NotifyIconW(NIM_ADD, &icon) != 0
        }
    }

    #[test]
    fn save_notification_utf16_boundaries() {
        assert_eq!(wide::<3>("图🌿"), [0x56fe, 0, 0]);
        assert_eq!(wide::<4>("🌿图像")[3], 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn save_notification_delivery() {
        let api = json!({"2":{"class_type":NOTIFY},"1":{"class_type":"Other"}});
        for empty in [false, true] {
            let mut seen = Vec::new();
            let mut send = |ev| {
                if let Event::Notification(body) = ev {
                    seen.push(body)
                }
            };
            let mut d = Delivery::default();
            let out = json!({"mode":["on empty queue"],"message":["完成"]});
            for id in ["1", "2", "2"] {
                d.output(&api, id, &out, &mut send)
            }
            assert_eq!(d.pending.len(), 1);
            d.since = Some(Instant::now() - Duration::from_secs(1));
            d.finish(|| empty, &mut send);
            assert_eq!(seen.len(), usize::from(empty));
        }
    }
}
