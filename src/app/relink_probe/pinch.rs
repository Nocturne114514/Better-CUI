//! 与 scripts/compat/pinch.py 使用同一批逻辑坐标。第一指还要合成左键，
//! 否则测试会漏过捏合期间误改节点及抬指时意外打开编辑器的情况。
use super::*;
use egui::{
    TouchDeviceId, TouchId,
    TouchPhase::{self, *},
};

/// 遵循 egui-winit 的顺序。先送原始触点，再为主触点送指针模拟事件。
pub(crate) fn contact(events: &mut Vec<Event>, id: u64, phase: TouchPhase, pos: Pos2) {
    events.push(Event::Touch {
        device_id: TouchDeviceId(7),
        id: TouchId(id),
        phase,
        pos,
        force: None,
    });
    if id != 1 {
        return;
    }
    if matches!(phase, Start | Move) {
        events.push(Event::PointerMoved(pos));
    }
    if matches!(phase, Start | End) {
        events.push(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: phase == Start,
            modifiers: Modifiers::NONE,
        });
    }
    if matches!(phase, End | Cancel) {
        events.push(Event::PointerGone);
    }
}

impl App {
    pub(crate) fn pinch_example() -> Result<Self> {
        Ok(Self::replay(parse(crate::SAMPLE)?, Scene::Pinch))
    }

    /// 独立场景避免改变固定分辨率探针的基线。只有该入口可以改变窗口尺寸。
    pub(crate) fn resize_example() -> Result<Self> {
        Ok(Self::replay(parse(crate::SAMPLE)?, Scene::Resize))
    }

    pub(crate) fn is_resize_probe(&self) -> bool {
        self.relink_probe
            .is_some_and(|probe| probe.scene == Scene::Resize)
    }

    pub(super) fn pinch_input(&mut self, raw: &mut RawInput, phase: usize) -> Result<()> {
        raw.focused = true;
        // 测量窗口隐藏时，桌面焦点不应覆盖合成输入。
        raw.events.clear();
        raw.time = Some(100. + self.relink_probe.unwrap().frame as f64 / 30.);
        let events = &mut raw.events;
        let p = pos2;
        let (group, step) = (phase / 8, phase % 8);
        let (a, b, c, d, target) = match group {
            0 => (
                p(640., 520.),
                p(840., 520.),
                p(590., 520.),
                p(890., 520.),
                [1.5, -67.5, 180.],
            ),
            1 => (
                p(275., 225.),
                p(475., 225.),
                p(225., 225.),
                p(525., 225.),
                [1.5, 115., 247.5],
            ),
            2 => (
                p(650., 530.),
                p(654., 530.),
                p(750., 530.),
                p(850., 530.),
                [2., -300., -50.],
            ),
            _ => (
                p(650., 530.),
                p(850., 530.),
                p(851., 530.),
                p(910., 530.),
                [1.3, 56.14677, 153.],
            ),
        };
        ensure!(
            self.doc == self.saved
                && self.undo.is_empty()
                && self.redo.is_empty()
                && self.widget.is_none()
                && self.search.is_none(),
            "双指回放误触编辑，组 {group} 帧 {step}"
        );
        // 在下组复位之前验证抬指后的小幅滚轮。若上一组还捕获着输入，或
        // Ctrl 同时触发了界面缩放，此处的倍率或指针锚点就会偏离。
        if group == 2 && step == 0 {
            ensure!(
                (self.canvas.zoom - 1.65).abs() < 0.001
                    && (self.canvas.offset - vec2(51.5, 227.25)).length() < 0.001,
                "抬指后滚轮缩放异常，倍率 {} 偏移 {:?}",
                self.canvas.zoom,
                self.canvas.offset
            );
        }
        match step {
            0 => {
                self.canvas.fit = false;
                self.canvas.zoom = 1.;
                self.canvas.offset = vec2(200., 240.);
                contact(events, 1, Start, a);
            }
            1 => contact(events, 2, Start, b),
            2 => contact(events, if group < 2 { 1 } else { 2 }, Move, c),
            3 => contact(events, 2, Move, d),
            4 if group == 0 => contact(events, 2, Move, p(890., 600.)),
            5 if group == 0 => contact(events, 1, Move, p(590., 600.)),
            6 => {
                contact(events, 2, End, if group == 0 { p(890., 600.) } else { d });
                contact(
                    events,
                    1,
                    End,
                    match group {
                        0 => p(590., 600.),
                        1 => c,
                        _ => a,
                    },
                );
            }
            7 if group == 1 => {
                events.push(Event::PointerMoved(p(750., 450.)));
                events.push(Event::MouseWheel {
                    delta: vec2(0., 3.),
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Unknown,
                    phase: Move,
                    modifiers: Modifiers::CTRL,
                });
            }
            _ => {}
        }
        if step >= 6 {
            let state = [self.canvas.zoom, self.canvas.offset.x, self.canvas.offset.y];
            ensure!(
                state
                    .into_iter()
                    .zip(target)
                    .all(|(a, b)| (a - b).abs() < 0.001),
                "捏合视口与浏览器不符，组 {group} 帧 {step} 视口 {state:?}"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "pinch_tests.rs"]
mod tests;
