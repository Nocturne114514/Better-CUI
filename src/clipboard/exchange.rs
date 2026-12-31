//! 与原版浏览器共享 HTML 元数据。只解析固定标记内的 Base64 JSON，
//! 不渲染 HTML，不访问其中的 URL。纯文本保留本地格式的悬空边等扩展。
use super::*;
use base64::prelude::*;

fn decoration(fragment: &V, link: &V) -> V {
    let official = crate::graph::presentation::get(fragment, link);
    let source = if official.is_object() {
        Some(official)
    } else {
        list(&fragment["extra"]["linkExtensions"])
            .iter()
            .find(|e| e["id"] == *slot(link, 0))
    };
    let mut v = json!({});
    if let Some(src) = source {
        if src["hidden"].is_boolean() {
            v["hidden"] = src["hidden"].clone();
        }
        if src["label"].is_string() {
            v["label"] = src["label"].clone();
        }
    }
    v
}

/// 用刚分配的边编号保存显隐和标签。路径本身随后由 routes::append 重建。
pub(super) fn presentation(out: &mut V, fragment: &V, link: &V) -> Result<()> {
    let mut data = decoration(fragment, link);
    if data == json!({}) {
        return Ok(());
    }
    let last = out["links"]
        .as_array_mut()
        .and_then(|a| a.last_mut())
        .context("缺少新连线")?;
    if let Some(obj) = last.as_object_mut() {
        obj.extend(data.as_object().unwrap().clone());
    } else {
        data["id"] = slot(last, 0).clone();
        ensure!(
            out["extra"].is_null() || out["extra"].is_object(),
            "无效工作流扩展"
        );
        // 旧版 Better-CUI 也从 linkExtensions 取标签，保留兼容副本。
        // 原版只读取按新编号重新建立的 linkPresentation 表。
        let table = &mut out["extra"]["linkPresentation"];
        ensure!(table.is_null() || table.is_object(), "连线标签表格式无效");
        let mut item = data.clone();
        item.as_object_mut().unwrap().remove("id");
        table[key(&data["id"])] = item;
        if out["extra"]["linkExtensions"].is_null() {
            out["extra"]["linkExtensions"] = json!([]);
        }
        out["extra"]["linkExtensions"]
            .as_array_mut()
            .context("连线扩展格式无效")?
            .push(data);
    }
    Ok(())
}

/// 将旧数组边和新版对象边统一成原版剪贴板使用的格式。
pub(super) fn link_object(fragment: &V, link: &V) -> V {
    let mut obj = decoration(fragment, link);
    for k in 0..6 {
        set_slot(&mut obj, k, slot(link, k).clone());
    }
    obj
}

pub(super) fn html(fragment: &V) -> Result<String> {
    let mut routes = crate::routes::Routes::read(fragment)?;
    // 上游的选区格式没有 floatingLinks。只导出已连接路径，完整副本仍在纯文本中。
    routes.floating.clear();
    let links: Vec<_> = list(&fragment["links"])
        .iter()
        .map(|l| link_object(fragment, l))
        .collect();
    let mut data = json!({"nodes":fragment["nodes"],"groups":list(&fragment["groups"]),
        "links":links,"subgraphs":list(&fragment["subgraphs"]),"reroutes":[],"version":1});
    routes.write(&mut data)?;
    // 外部边可借用选区外的 parentId，不能让内部路径的重建过程过滤这些引用。
    for (name, key) in [("links", "inputLinks"), ("reroutes", "inputReroutes")] {
        let extra = list(&fragment[key]);
        if !extra.is_empty() {
            if data[name].is_null() {
                data[name] = json!([]);
            }
            data[name]
                .as_array_mut()
                .context("缺少边或分线点数组")?
                .extend_from_slice(extra);
        }
    }
    let obj = data.as_object_mut().unwrap();
    obj.shift_remove("version");
    obj.shift_remove("state");
    // 原版复制时 clone() 断开外侧连接。由粘贴模式决定是否重连边表中的上游。
    for n in data["nodes"].as_array_mut().context("缺少节点")? {
        if let Some(inputs) = n.get_mut("inputs").and_then(V::as_array_mut) {
            for p in inputs {
                p["link"] = V::Null;
            }
        }
        if let Some(outputs) = n.get_mut("outputs").and_then(V::as_array_mut) {
            for p in outputs {
                p["links"] = json!([]);
            }
        }
        for k in ["size", "pos"] {
            if n[k].is_object() {
                n[k] = json!(pair(&n[k]));
            }
        }
    }
    let bytes = serde_json::to_vec(&data)?;
    ensure!(bytes.len() < LIMIT, "原版剪贴板片段过大");
    let b64 = BASE64_STANDARD.encode(bytes);
    Ok(format!(
        r#"<meta charset="utf-8"><div><span data-comfy-metadata="{b64}"></span></div><span style="white-space:pre-wrap;">Text</span>"#
    ))
}

pub(super) fn extract(html: &str) -> Option<String> {
    if html.len() > LIMIT * 2 {
        return None;
    }
    let raw = ["<span data-comfy-metadata=\"", "<span data-metadata=\""]
        .iter()
        .find_map(|tag| {
            html.split_once(tag)
                .and_then(|(_, s)| s.split_once('"').map(|(b, _)| b))
        })?;
    let data = BASE64_STANDARD.decode(raw).ok()?;
    if data.len() >= LIMIT {
        return None;
    }
    String::from_utf8(data).ok()
}

/// 仅规范化选区内部边和连续分线点。显式重连的外部输入由 incoming 提前保存。
pub(super) fn normalize(g: &mut V) -> Result<()> {
    ensure!(
        g["links"].is_array()
            && g["groups"].is_array()
            && g["reroutes"].is_array()
            && g["subgraphs"].is_array()
            && g.get("version").is_none(),
        "需要节点片段，请用 Ctrl+O 打开完整工作流"
    );
    let ids: HashSet<_> = list(&g["nodes"]).iter().map(|n| key(&n["id"])).collect();
    let mut points = HashMap::new();
    for p in list(&g["reroutes"]) {
        let id = p["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .context("无效分线点")?;
        ensure!(points.insert(id, p.clone()).is_none(), "分线点编号重复");
    }
    let mut routes = crate::routes::Routes::default();
    let mut links = Vec::new();
    let mut total = 0usize;
    for l in list(&g["links"]) {
        ensure!(l.is_object() && l["id"].is_number(), "无效剪贴板连线");
        if !ids.contains(&key(&l["origin_id"])) || !ids.contains(&key(&l["target_id"])) {
            continue;
        }
        let mut path = vec![];
        let mut seen = HashSet::new();
        let mut at = l["parentId"].as_u64();
        while let Some(id) = at
            && let Some(p) = points.get(&id)
        {
            total += 1;
            ensure!(
                total <= 1_000_000 && seen.insert(id),
                "分线点路径无效或过长"
            );
            path.push(id);
            at = p["parentId"].as_u64();
        }
        path.reverse();
        routes.paths.push(path);
        links.push(l.clone());
    }
    routes.points = list(&g["reroutes"]).to_vec();
    g["links"] = V::Array(links);
    g["version"] = json!(1);
    g["format"] = json!("Better-CUI/1");
    routes.write(g)
}

#[cfg(all(windows, not(test)))]
pub fn publish(_ctx: &egui::Context, fragment: &V) -> Result<()> {
    use clipboard_win::{Clipboard, raw, register_format};
    // 在获取系统锁前完成序列化。两种格式同时写入成功后调用方才会执行剪切。
    let data = html(fragment)?;
    let text = fragment.to_string();
    let format = register_format("HTML Format")
        .context("无法注册 HTML 剪贴板格式")?
        .get();
    let _guard = Clipboard::new_attempts(10).map_err(|_| anyhow::anyhow!("剪贴板忙，请重试"))?;
    raw::set_string(&text).map_err(|_| anyhow::anyhow!("无法复制节点"))?;
    raw::set_html(format, &data).map_err(|_| anyhow::anyhow!("无法写入原版格式"))?;
    Ok(())
}

#[cfg(any(not(windows), test))]
pub fn publish(ctx: &egui::Context, fragment: &V) -> Result<()> {
    ctx.copy_text(fragment.to_string());
    Ok(())
}

#[cfg(windows)]
pub fn paste_event() -> Option<egui::Event> {
    use clipboard_win::{Clipboard, raw, register_format};
    let format = register_format("HTML Format")?.get();
    let _guard = Clipboard::new_attempts(5).ok()?;
    if raw::size(format)?.get() > LIMIT * 2 {
        return None;
    }
    let mut html = vec![];
    raw::get_html(format, &mut html).ok()?;
    let payload = extract(std::str::from_utf8(&html).ok()?)?;
    // CF_UNICODETEXT 中的本地副本还包含悬空线等扩展，优先保留。
    let mut plain = vec![];
    if raw::size(clipboard_win::formats::CF_UNICODETEXT).is_some_and(|size| size.get() <= LIMIT * 2)
        && raw::get_string(&mut plain).is_ok()
        && plain.starts_with(br#"{"format":"Better-CUI/1","#)
    {
        return Some(egui::Event::Paste(String::from_utf8(plain).ok()?));
    }
    Some(egui::Event::Paste(payload))
}
