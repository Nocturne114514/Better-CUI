//! 只向内置合成图注入 H/V、普通拖动、Ctrl 框选与滚轮，不依赖桌面焦点。
//! 每轮恢复工具、选区、相机，防止通过重设文档或视口掩盖上一轮的误编辑。
use super::*;

impl App {
    pub(crate) fn hand_example() -> Result<Self> {
        let mut a = Self::replay(parse(crate::SAMPLE)?, Scene::Hand);
        a.canvas.fit = false;
        a.canvas.zoom = 1.;
        a.canvas.offset = vec2(240., 240.);
        Ok(a)
    }

    pub(super) fn hand_probe_input(&mut self, raw: &mut RawInput, phase: usize) -> Result<()> {
        raw.focused = true;
        raw.events.clear();
        raw.time = Some(100. + self.relink_probe.unwrap().frame as f64 / 30.);
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let mods = if (12..=15).contains(&phase) {
            ctrl
        } else {
            Modifiers::NONE
        };
        raw.events.push(Event::ModifiersChanged(mods));
        let start = pos2(340., 225.);
        let end = start + vec2(40., 32.);
        let key = |key, pressed| Event::Key {
            key,
            physical_key: None,
            modifiers: mods,
            pressed,
            repeat: false,
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            modifiers: mods,
            pressed,
        };
        let view = |x: f32, y: f32, z: f32| {
            (self.canvas.zoom - z).abs() < 0.0001
                && (self.canvas.offset - vec2(x, y)).length() < 0.001
        };
        // 调度在当前帧绘制前完成，所有断言都检查上一帧实际消费输入后的结果。
        let events = &mut raw.events;
        match phase {
            0 | 1 => events.push(key(Key::H, phase == 0)),
            2 => {
                ensure!(
                    view(240., 240., 1.) && self.canvas.selected.is_empty(),
                    "手形回放初始状态不一致"
                );
                events.extend([Event::PointerMoved(start), button(start, true)]);
            }
            3..=6 => events.push(Event::PointerMoved(
                start.lerp(end, (phase - 2) as f32 / 4.),
            )),
            7 => events.push(button(end, false)),
            8 | 10 => {
                if phase == 8 {
                    ensure!(
                        view(280., 272., 1.) && self.canvas.selected.is_empty(),
                        "手形拖动节点未正确平移"
                    );
                } else {
                    ensure!(view(270., 273.5, 1.1), "手形滚轮未以鼠标为锚点");
                }
                events.push(Event::MouseWheel {
                    delta: vec2(0., if phase == 8 { 120. } else { -120. }),
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                    modifiers: mods,
                });
            }
            12 => {
                ensure!(view(280., 272., 1.), "手形反向滚轮未回到原倍率");
                events.push(button(end, true));
            }
            13 => events.push(Event::PointerMoved(end + vec2(40., 32.))),
            14 => events.push(button(end + vec2(40., 32.), false)),
            16 | 17 => {
                ensure!(
                    self.canvas.selected == [0] && view(280., 272., 1.),
                    "手形 Ctrl 框选不匹配"
                );
                events.push(key(Key::V, phase == 16));
            }
            18 => {
                let blank = pos2(128., 158.);
                events.extend([Event::PointerMoved(blank), button(blank, true)]);
            }
            19 => events.push(button(pos2(128., 158.), false)),
            20 | 21 => {
                ensure!(self.canvas.selected.is_empty(), "V 没有恢复空白处取消选区");
                events.push(key(Key::H, phase == 20));
            }
            22 => events.extend([Event::PointerMoved(end), button(end, true)]),
            23..=26 => events.push(Event::PointerMoved(
                end.lerp(start, (phase - 22) as f32 / 4.),
            )),
            27 => events.push(button(start, false)),
            28 | 29 => events.push(key(Key::V, phase == 28)),
            31 => ensure!(
                view(240., 240., 1.)
                    && self.canvas.selected.is_empty()
                    && self.doc == self.saved
                    && self.undo.is_empty()
                    && self.redo.is_empty(),
                "手形回放修改了文档、历史或视口"
            ),
            _ => {}
        }
        Ok(())
    }
}
