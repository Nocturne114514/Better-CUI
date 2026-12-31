//! 在 egui 消费输入之前识别画布双指手势。egui-winit 会为首个触点另外发送
//! 鼠标移动、左键和离开事件。单指照常操作控件；第二指接管后不能把这些事件
//! 交给节点拖动、接线和菜单，否则捏合结束时会额外提交一次编辑。
use super::*;
use egui::{Context, Event, PointerButton, RawInput, TouchDeviceId, TouchId, TouchPhase};

/// 只有屏幕上实际点亮的圆环能让触摸从该处起线。重叠点的左右两边
/// 可能属于不同的线，视口发生变化后也不能沿用旧的屏幕位置。
#[derive(Clone, Copy, PartialEq)]
pub(super) struct LitSlot {
    pub id: u64,
    pub left: bool,
    pub center: Pos2,
}

struct Contact {
    origin: Pos2,
    slot: Option<LitSlot>,
    device: TouchDeviceId,
    id: TouchId,
    pos: Pos2,
    eligible: bool,
}

#[derive(Clone, Copy)]
struct Base {
    gap: f32,
    zoom: f32,
    center: Pos2,
}

#[derive(Default)]
pub(super) struct Navigation {
    contacts: Vec<Contact>,
    pub(super) lit: Option<LitSlot>,
    base: Option<Base>,
    captured: bool,
    // egui-winit 已把物理触点除以原生 DPI 和界面缩放倍率。
    // 分帧上报的触点必须使用同一坐标系才能计算指距和中心。
    pixels_per_point: f32,
}

impl Navigation {
    /// egui 在越过拖动阈值时才确定起点。按下后画布已隐藏手柄，
    /// 因此要比较落指前的高亮，不能在拖动开始时重新猜测用户看见了什么。
    pub(super) fn slot_filter(&self) -> impl Fn(Pos2, LitSlot) -> bool + use<> {
        let touch = self
            .contacts
            .first()
            .filter(|c| c.eligible)
            .map(|c| (c.origin, c.slot));
        move |press, slot| touch.is_none_or(|(origin, lit)| origin != press || lit == Some(slot))
    }

    fn pair(&self, zoom: f32) -> Option<Base> {
        let [a, b] = self.contacts.as_slice() else {
            return None;
        };
        if !a.eligible || !b.eligible || a.device != b.device {
            return None;
        }
        Some(Base {
            gap: a.pos.distance(b.pos),
            zoom,
            center: a.pos.lerp(b.pos, 0.5),
        })
    }

    /// 触点距离相对最初的基准，平移量相对上次中心。原版在新中心周围缩放，
    /// 再把中心的位移按吸附前的倍率折回世界坐标。两指同时移动时次序不能颠倒。
    fn update(&mut self, canvas: &mut Canvas) {
        let Some(next) = self.pair(canvas.zoom) else {
            return;
        };
        let Some(base) = &mut self.base else { return };
        if base.gap < 8. {
            // 两个几乎重合的触点不应把一个像素的抖动放大到全屏。
            *base = next;
            return;
        }
        let scale = base.zoom * next.gap / base.gap;
        if !scale.is_finite() || scale <= 0. {
            return;
        }
        let scale = scale.clamp(0.1, 10.);
        let zoom = snap(scale);
        let offset = next.center.to_vec2() - canvas.world(next.center).to_vec2() * zoom
            + (next.center - base.center) * (zoom / scale);
        if offset.is_finite() {
            canvas.offset = offset;
            canvas.zoom = zoom;
            base.center = next.center;
        }
    }
}

fn snap(z: f32) -> f32 {
    if (z - 1.).abs() < 0.01 { 1. } else { z }
}

impl Canvas {
    /// 手势、滚轮遵守原版的交互范围。适应整图和定位仍可低于 10%，
    /// 让巨大工作流打开时能先看到整体布局。
    pub(super) fn input_zoom(&mut self, anchor: Pos2, ratio: f32) {
        let target = snap((self.zoom * ratio).clamp(0.1, 10.));
        if target != self.zoom {
            self.zoom_at(anchor, target / self.zoom);
        }
    }

    pub(crate) fn has_contacts(&self) -> bool {
        !self.navigation.contacts.is_empty()
    }

    /// 以上一帧实际绘制的中央区域决定手势归属。只在落指时检查边界，已开始的
    /// 捏合可以越过面板；从面板、小地图、文本框或弹层开始的操作不能反向接管。
    pub(crate) fn gesture_input(
        &mut self,
        ctx: &Context,
        input: &mut RawInput,
        map: &minimap::Minimap,
        enabled: bool,
    ) {
        let mut nav = std::mem::take(&mut self.navigation);
        let mut block = nav.captured;
        let mut cancel = false;
        let view = self.viewport;
        let editing = self.editing;
        let allowed = |p: Pos2| {
            enabled
                && view.contains(p)
                && !map.covers(view, p)
                && !editing.is_some_and(|r| r.contains(p))
                && ctx
                    .layer_id_at(p)
                    .is_none_or(|l| l.order == egui::Order::Background)
        };
        let modified_key = |m: egui::Modifiers| m.ctrl || m.shift || m.command;
        let mut modified = ctx.input(|i| modified_key(i.modifiers));
        if !input.focused
            || input
                .events
                .iter()
                .any(|e| matches!(e, Event::WindowFocused(false)))
        {
            cancel = nav.contacts.iter().any(|c| c.eligible);
            nav = Navigation::default();
        } else {
            // 此处在 run_ui 之前，Context 的像素密度仍可能是上一帧的值。
            // 显示比例变化时，窗口原点也可能移动，无法仅靠比例恢复旧触点。
            // 保留当前视口，吞掉这次操作剩余的模拟鼠标事件，待全部抬指后再计量。
            let dpi = input.viewport().native_pixels_per_point.unwrap_or(1.) * ctx.zoom_factor();
            let changed = nav.pixels_per_point != dpi;
            nav.pixels_per_point = dpi;
            if changed && nav.contacts.iter().any(|c| c.eligible) {
                nav.captured = true;
                block = true;
            }
            if !enabled || changed {
                nav.base = None;
                for touch in &mut nav.contacts {
                    touch.eligible = false;
                }
            }
            let mut pointer = ctx.pointer_hover_pos();
            for event in &input.events {
                let Event::Touch {
                    device_id,
                    id,
                    phase,
                    pos,
                    ..
                } = *event
                else {
                    // 触控板可能只发送倍率，完全没有 Touch。保留系统给出的连续倍率，
                    // 在指针处缩放，不将 Ctrl+滚轮产生的 egui 汇总倍率再算一次。
                    match *event {
                        Event::ModifiersChanged(m) => modified = modified_key(m),
                        Event::PointerMoved(p) => pointer = Some(p),
                        Event::PointerGone => pointer = None,
                        Event::Zoom(ratio)
                            if !block
                                && nav.contacts.is_empty()
                                && self.drag.is_none()
                                && ratio.is_finite()
                                && ratio > 0.
                                && ratio != 1.
                                && let Some(anchor) = pointer.filter(|p| allowed(*p)) =>
                        {
                            // 系统只给单次增量，没有起始指距。每次吸附 100% 会把连续
                            // 的 0.5% 小步全部抹掉，使用户无法从原始倍率开始缩放。
                            let target = (self.zoom * ratio).clamp(0.1, 10.);
                            self.zoom_at(anchor, target / self.zoom);
                        }
                        _ => {}
                    }
                    continue;
                };
                let index = nav
                    .contacts
                    .iter()
                    .position(|c| c.device == device_id && c.id == id);
                match phase {
                    TouchPhase::Start if index.is_none() => {
                        nav.contacts.push(Contact {
                            origin: pos,
                            slot: nav.lit.take(),
                            device: device_id,
                            id,
                            pos,
                            eligible: !modified && allowed(pos),
                        });
                        nav.base = nav.pair(self.zoom);
                        // 第一指按住画布、第二指落在小地图或面板上时，两边都不缩放。
                        // 仍须吞掉第一指的模拟点击，连续两次这样的操作不应弹出搜索。
                        if let [a, b] = nav.contacts.as_slice()
                            && a.eligible
                            && a.device == b.device
                        {
                            nav.captured = true;
                            block = true;
                        }
                        if nav.base.is_some() {
                            self.fit = false;
                            self.camera = Default::default();
                            self.focus_node = None;
                        }
                    }
                    TouchPhase::Move if pos.is_finite() => {
                        if let Some(i) = index {
                            nav.contacts[i].pos = pos;
                            if !modified {
                                nav.update(self);
                            }
                        }
                    }
                    TouchPhase::End | TouchPhase::Cancel => {
                        if let Some(i) = index {
                            let c = nav.contacts.remove(i);
                            cancel |= phase == TouchPhase::Cancel && c.eligible;
                            nav.base = None;
                            // 第一指先抬起时，winit 仍可能将剩下的移动映射为鼠标。
                            // 两指全部离开前不允许这串事件再次开始拖动。
                            if nav.contacts.is_empty() {
                                nav.captured = false;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.navigation = nav;
        if block || cancel {
            self.drag = None;
            self.empty_click = None;
            // 取消左键不能伪造一次释放：释放在 egui 里可能触发点击或接线落点。
            // PointerGone 本身也不会清掉按键，因此同时结束已存在的指针捕获。
            ctx.stop_dragging();
            ctx.input_mut(|i| i.pointer = Default::default());
            input.events.retain(|e| {
                !matches!(
                    e,
                    Event::PointerMoved(_)
                        | Event::PointerGone
                        | Event::PointerButton {
                            button: PointerButton::Primary,
                            ..
                        }
                        | Event::Zoom(_)
                )
            });
        }
    }
}
