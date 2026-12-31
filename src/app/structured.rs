//! 提升到实例的对象和列表以原始 JSON 编辑。草稿只留在所在窗口，
//! 点击应用前不改文档。撤销、重开和外部更新不能让过期草稿覆盖新值。
use super::*;

pub(super) fn supported(v: &V) -> bool {
    v.is_array() || v.is_object()
}

fn checked(original: &V, raw: &str) -> Result<V> {
    let next: V = serde_json::from_str(raw)
        .map_err(|e| anyhow::anyhow!("JSON 格式有误，行 {}，列 {}", e.line(), e.column()))?;
    ensure!(
        supported(&next) && next.is_array() == original.is_array(),
        "请保留原来的对象或数组类型"
    );
    crate::subgraph::check_widget_value(&next)?;
    Ok(next)
}

#[derive(Clone, Default)]
struct Draft {
    original: V,
    text: String,
    error: Option<String>,
}

pub(super) fn editor(ui: &mut Ui, field: &str, spec: &V, value: &mut V) {
    let id = ui.scope_id().with(("structured", field));
    let writable = !["read_only", "disabled", "hidden"]
        .iter()
        .any(|k| spec[1][*k] == true);
    let mut draft = ui
        .data_mut(|d| d.remove_temp::<Draft>(id))
        .filter(|d| writable && d.original == *value);
    if draft.is_none() {
        let summary = if let Some(a) = value.as_array() {
            format!("数组 · {} 项", a.len())
        } else {
            format!("对象 · {} 个字段", value.as_object().map_or(0, |o| o.len()))
        };
        ui.horizontal_wrapped(|ui| {
            ui.weak(summary);
            if writable && ui.button("编辑 JSON…").clicked() {
                draft = Some(Draft {
                    original: value.clone(),
                    text: serde_json::to_string_pretty(value).unwrap_or_default(),
                    error: None,
                });
            }
        });
    } else if let Some(d) = draft.as_mut() {
        egui::ScrollArea::vertical()
            .id_salt(id)
            .max_height(180.)
            .show(ui, |ui| {
                if ui
                    .add(
                        egui::TextEdit::multiline(&mut d.text)
                            .id(id.with("edit"))
                            .code_editor()
                            .desired_width(f32::INFINITY)
                            .desired_rows(4),
                    )
                    .changed()
                {
                    d.error = None;
                }
            });
        if let Some(msg) = &d.error {
            ui.colored_label(C::LIGHT_YELLOW, msg);
        }
        let close = ui
            .horizontal(|ui| {
                if ui.button("应用 JSON").clicked() {
                    match checked(value, &d.text) {
                        Ok(next) => {
                            *value = next;
                            return true;
                        }
                        Err(e) => d.error = Some(e.to_string()),
                    }
                }
                ui.button("放弃编辑").clicked()
            })
            .inner;
        if close {
            return;
        }
    }
    if let Some(d) = draft {
        ui.data_mut(|data| data.insert_temp(id, d));
    }
}

#[cfg(test)]
#[test]
fn structured_edit_is_transactional() -> Result<()> {
    let old = json!({"crop":{"width":80}});
    for raw in ["{", "[]", "null", r#"{"__value__":[]}"#] {
        assert!(checked(&old, raw).is_err());
    }
    assert_eq!(
        checked(&old, r#"{"crop":{"width":120}}"#)?["crop"]["width"],
        120
    );
    assert_eq!(checked(&json!([]), r#"["1",0]"#)?, json!(["1", 0]));
    Ok(())
}
