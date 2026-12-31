//! 节点库回放只操作内置渐变示例。对照两种放置方式、取消和历史，
//! 直接使用本轮的行坐标，确保搜索结果确实出现在视口中。
use super::*;

impl App {
    pub(crate) fn shelf_example(catalog: V) -> Result<Self> {
        ensure!(catalog["EmptyImage"].is_object(), "目录缺少 EmptyImage");
        let mut app = Self::replay(parse(crate::SAMPLE)?, Scene::Shelf);
        app.catalog = catalog;
        app.reconnect = Some(String::new());
        app.toggle_nodes();
        app.node_library.search_for("EmptyImage");
        app.canvas.fit = false;
        app.canvas.zoom = 0.75;
        app.canvas.offset = vec2(380., 220.);
        Ok(app)
    }

    pub(crate) fn folder_example(catalog: V) -> Result<Self> {
        let mut app = Self::shelf_example(catalog)?;
        app.relink_probe.as_mut().unwrap().scene = Scene::Folders;
        app.node_library.folder_demo();
        Ok(app)
    }

    pub(super) fn shelf_input(&mut self, raw: &mut RawInput, phase: usize) -> Result<()> {
        raw.focused = true;
        raw.time = Some(100. + self.relink_probe.unwrap().frame as f64 / 30.);
        raw.events.clear();
        let from = self
            .node_library
            .example_hit
            .context("节点库未显示回放目标")?;
        let to = pos2(860., 520.);
        let mouse = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let events = &mut raw.events;
        let checked = || -> Result<()> {
            let i = list(&self.saved["nodes"]).len();
            let node = &self.doc["nodes"][i];
            let correct = if self.node_library.demo_blueprint {
                let defs = subgraphs(&self.doc);
                let d = defs
                    .iter()
                    .find(|d| d["id"] == node["type"])
                    .context("未找到放置的子图定义")?;
                verify_links(d)?;
                defs.len() == subgraphs(&self.saved).len() + 1
                    && node["title"] == "渐变合成"
                    && list(&d["nodes"]).len() == 2
                    && !list(&d["links"]).is_empty()
                    && self.doc["links"] == self.saved["links"]
            } else {
                node["type"] == "EmptyImage"
            };
            ensure!(
                // 原版初次放置会选中新节点。撤销后该 ID 不再存在，
                // 重做恢复文档时不重建已经消失的旧选区。
                (if phase == 10 {
                    self.canvas.selected.is_empty()
                } else {
                    self.canvas.selected == [i]
                }) && correct
                    && (Pos2::from(pair(&node["pos"])) - self.canvas.world(to)).length() < 0.01
                    && self.undo.len() == 1
                    && !self.placing_node(),
                "节点库第 {phase} 步位置、选区或历史不匹配"
            );
            Ok(())
        };
        match phase {
            0 | 14 | 22 => {
                ensure!(
                    self.doc == self.saved && self.undo.is_empty(),
                    "放置前文档未恢复"
                );
                events.extend([Event::PointerMoved(from), mouse(from, true)]);
            }
            1 | 23 => events.push(mouse(from, false)),
            2 | 24 => {
                ensure!(
                    self.placing_node() && self.doc == self.saved,
                    "单击后应仅出现放置预览"
                );
                events.push(Event::PointerMoved(to));
            }
            3 => events.push(mouse(to, true)),
            4 | 17 => events.push(mouse(to, false)),
            5 | 10 | 18 => checked()?,
            8 | 21 => ensure!(
                self.doc == self.saved && !self.placing_node() && self.undo.is_empty(),
                "取消或撤销后文档不一致"
            ),
            27..=31 => {
                // 使用取消后的空档，连续单击两次星号。两次之间必须确实翻转，
                // 不能只看最终文档未改变而漏掉命中失败或旧像素残留。
                let (star, selected) = self.node_library.example_star()?;
                ensure!(
                    selected == matches!(phase, 29 | 30)
                        && self.doc == self.saved
                        && !self.placing_node()
                        && self.undo.is_empty(),
                    "星标第 {phase} 步状态不一致"
                );
                if phase < 31 {
                    events.extend([Event::PointerMoved(star), mouse(star, phase % 2 == 1)]);
                }
            }
            15 => events.push(Event::PointerMoved(from.lerp(to, 0.5))),
            16 => events.push(Event::PointerMoved(to)),
            6 | 7 | 9 | 11 | 12 | 13 | 19 | 20 | 25 | 26 => {
                let key = match phase {
                    9 | 11 => Key::Y,
                    25 | 26 => Key::Escape,
                    _ => Key::Z,
                };
                let pressed = matches!(phase, 6 | 9 | 12 | 19 | 25);
                let modifiers = if pressed && key != Key::Escape {
                    Modifiers::COMMAND | Modifiers::CTRL
                } else {
                    Modifiers::NONE
                };
                events.extend([
                    Event::ModifiersChanged(modifiers),
                    Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        modifiers,
                        repeat: false,
                    },
                ]);
            }
            _ => {}
        }
        Ok(())
    }
}
