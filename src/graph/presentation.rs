//! 原版将单条连线的显隐和名称写入工作流。v0.4 的数组边按 ID
//! 索引到 extra.linkPresentation，v1 边直接携带字段。两者都不参与推理。
use super::*;

pub(crate) enum Change {
    Hide(bool),
    Rename(String),
}

pub(crate) fn get<'a>(graph: &'a V, link: &'a V) -> &'a V {
    if link.is_object() {
        link
    } else if let Some(table) = graph["extra"]["linkPresentation"].as_object() {
        table.get(&key(slot(link, 0))).unwrap_or(&V::Null)
    } else {
        &V::Null
    }
}

/// 由 ID 查找，防止弹窗打开后删线导致数组错位。只有修改成功才提交文档，
/// 清除最后一个字段时去掉空表；未知扩展、路径和分线信息均原样保留。
pub(crate) fn update(g: &mut V, id: &V, change: Change) -> Result<()> {
    let edge = list(&g["links"])
        .iter()
        .position(|l| slot(l, 0) == id)
        .context("连线已删除")?;
    let modern = g["links"][edge].is_object();
    let k = key(id);
    let data = if modern {
        &mut g["links"][edge]
    } else {
        ensure!(
            g["extra"].is_null() || g["extra"].is_object(),
            "工作流扩展格式无效"
        );
        let table = &mut g["extra"]["linkPresentation"];
        ensure!(table.is_null() || table.is_object(), "连线标签表格式无效");
        &mut table[&k]
    };
    if data.is_null() {
        *data = json!({});
    }
    let obj = data.as_object_mut().context("连线标签格式无效")?;
    match change {
        Change::Hide(true) => {
            obj.insert("hidden".into(), json!(true));
        }
        Change::Hide(false) => {
            obj.remove("hidden");
        }
        Change::Rename(name) => {
            let label = name.trim();
            if label.is_empty() {
                obj.remove("label");
            } else {
                obj.insert("label".into(), json!(label));
            }
        }
    }
    if !modern {
        // 粘贴自旧版时可能已有 linkExtensions 副本。清除名称后不能在下一次
        // 复制时从旧字段复活。只更新已有显示字段，保留 parentId 和第三方数据。
        let mirror = [
            ("label", obj.get("label").cloned()),
            ("hidden", obj.get("hidden").cloned()),
        ];
        if obj.is_empty() {
            forget(g, id);
        }
        if let Some(items) = g
            .get_mut("extra")
            .and_then(|v| v.get_mut("linkExtensions"))
            .and_then(V::as_array_mut)
            && let Some(ext) = items
                .iter_mut()
                .find(|e| &e["id"] == id)
                .and_then(V::as_object_mut)
        {
            for (field, value) in mirror {
                if ext.contains_key(field) {
                    if let Some(v) = value {
                        ext.insert(field.into(), v);
                    } else {
                        ext.remove(field);
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn forget(g: &mut V, id: &V) {
    if let Some(extra) = g.get_mut("extra").and_then(V::as_object_mut)
        && let Some(table) = extra.get_mut("linkPresentation").and_then(V::as_object_mut)
        && table.remove(&key(id)).is_some()
        && table.is_empty()
    {
        extra.remove("linkPresentation");
    }
}
