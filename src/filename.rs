//! 保存节点在提交时解析前缀。模板仍留在工作流中，用户改种子、改日期或重开
//! 文档后会按新的控件值计算。普通字符串和后端专用的 %width% 等标记不参与。
use crate::{graph::*, prompt};
use serde_json::Value as V;
use std::collections::HashSet;

pub const LM: &str = "Save Image (LoraManager)";
pub const NOTIFY: &str = "SystemNotification|pysssss";

/// 与原版注册扩展的清单一致。仅凭参数名匹配会误改其他插件的模板语法。
fn supports(class: &str) -> bool {
    matches!(
        class,
        LM | "VHS_VideoCombine"
            | "SaveImage"
            | "SaveImageAdvanced"
            | "SaveSVGNode"
            | "SaveVideo"
            | "SaveAnimatedWEBP"
            | "SaveWEBM"
            | "SaveAudio"
            | "SaveAudioMP3"
            | "SaveAudioOpus"
            | "SaveAudioAdvanced"
            | "SaveGLB"
            | "Save3DAdvanced"
            | "SaveGaussianSplat"
            | "SavePointCloud"
            | "SaveAnimatedPNG"
            | "CLIPSave"
            | "VAESave"
            | "ModelSave"
            | "LoraSave"
            | "SaveLatent"
    )
}

/// 只收起与当前编码格式无关且未接线的控件。隐藏时仍保存和提交原值。
pub fn hidden(n: &V, keys: &[String], k: &str) -> bool {
    let expected = match k {
        "webp_method" => "webp",
        "jpeg_subsampling" => "jpeg",
        _ => return false,
    };
    if n["type"] != LM
        || list(&n["inputs"])
            .iter()
            .any(|p| !p["link"].is_null() && (p["name"] == k || p["name"] == "file_format"))
    {
        return false;
    }
    let Some(i) = keys.iter().position(|s| s == "file_format") else {
        return false;
    };
    let format = prompt::value(&n["widgets_values"], i, "file_format");
    matches!(text(&format), "jpeg" | "png" | "webp") && format != expected
}

// 一个执行图共用一次系统时间，避免跨零点时同一批次的文件散落在两个目录。
type Stamp = [i32; 6];
#[cfg(windows)]
fn now() -> Option<Stamp> {
    // SAFETY: 系统同步写入完整的 SYSTEMTIME，不保留指针。取本地时间，包含夏令时。
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    Some([t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond].map(i32::from))
}
#[cfg(unix)]
fn now() -> Option<Stamp> {
    let mut data = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r 使用调用方的缓冲，不与后台任务共享 C 的静态 tm。
    let t = unsafe {
        let clock = libc::time(std::ptr::null_mut());
        if libc::localtime_r(&clock, data.as_mut_ptr()).is_null() {
            return None;
        }
        data.assume_init()
    };
    Some([
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec,
    ])
}
#[cfg(not(any(unix, windows)))]
fn now() -> Option<Stamp> {
    None
}

fn date(f: &str, t: Stamp, lm: bool) -> String {
    let mut out = String::new();
    let mut it = f.chars().peekable();
    while let Some(c) = it.next() {
        if c == 'y' {
            let mut width = 1;
            while width < 4 && it.next_if_eq(&c).is_some() {
                width += 1
            }
            match width {
                4 => out.push_str(&t[0].to_string()),
                2 => out.push_str(&format!("{:02}", t[0] % 100)),
                3 if lm => out.push_str(&format!("{:02}y", t[0] % 100)),
                _ => out.extend(std::iter::repeat_n(c, width)),
            }
        } else if let Some(i) = "Mdhms".find(c) {
            let width = 1 + usize::from(it.next_if_eq(&c).is_some());
            out.push_str(&format!("{:0width$}", t[i + 1]));
        } else {
            out.push(c)
        }
    }
    out
}

/// 模仿浏览器把控件转换为文本的行为，文件名非法字符只替换在插入的值中。
/// 模板作者显式指定的目录分隔符要原样保留。
fn widget_text(v: &V) -> String {
    match v {
        V::Null => String::new(),
        V::Object(_) => "[object Object]".into(),
        V::Array(a) => a.iter().map(widget_text).collect::<Vec<_>>().join(","),
        V::Number(n) if n.is_f64() => n.as_f64().unwrap().to_string(),
        _ => key(v),
    }
}

/// 核心前端按实例递归，LoRA Manager 先看根图再看定义。相同定义只需收录一次，
/// 因为按名称只使用第一处匹配。这也防止禁用的循环定义导致无限递归。
fn collect<'a>(
    doc: &'a V,
    g: &'a V,
    seen: &mut HashSet<&'a str>,
    out: &mut Vec<&'a V>,
    depth: usize,
) {
    if depth > 24 {
        return;
    }
    for n in list(&g["nodes"]) {
        let class = text(&n["type"]);
        if let Some(sub) = subgraphs(doc).iter().find(|s| s["id"] == class)
            && seen.insert(class)
        {
            collect(doc, sub, seen, out, depth + 1);
        }
        out.push(n);
    }
}
fn resolve(nodes: &[&V], catalog: &V, name: &str, k: &str) -> Option<String> {
    let node = nodes
        .iter()
        .copied()
        .find(|n| {
            let class = text(&n["type"]);
            n["properties"]["Node name for S&R"]
                .as_str()
                .map_or(!supports(class) && class == name, |s| s == name)
        })
        .or_else(|| {
            nodes
                .iter()
                .copied()
                .find(|n| title(n, &catalog[text(&n["type"])]) == name)
        })?;
    let meta = &catalog[text(&node["type"])];
    let keys = prompt::names(node, meta);
    let i = keys.iter().position(|s| s == k)?;
    let vals = prompt::effective_values(node, meta, &keys);
    let v = prompt::value(&vals, i, k);
    Some(widget_text(&v).replace(
        |c: char| "/?<>\\:*|\"".contains(c) || c < ' ' || c == '\x7f',
        "_",
    ))
}

/// 只走一遍原始前缀。插入的字符串即使包含 %...% 也不会被二次解析。
fn expand(
    mut s: &str,
    nodes: &[&V],
    catalog: &V,
    stamp: Option<Stamp>,
    lm: bool,
) -> anyhow::Result<String> {
    let mut out = String::new();
    while let Some(start) = s.find('%') {
        let rest = &s[start + 1..];
        let Some(end) = rest.find('%') else { break };
        if end == 0 {
            out.push_str(&s[..=start]);
            s = rest;
            continue;
        }
        out.push_str(&s[..start]);
        let token = &rest[..end];
        let mut parts = token.split('.');
        let head = parts.next().unwrap();
        let replacement = match (parts.next(), parts.next()) {
            (Some(k), None) => resolve(nodes, catalog, head, k),
            _ => head
                .strip_prefix("date:")
                .and_then(|f| stamp.map(|t| date(f, t, lm))),
        };
        out.push_str(
            replacement
                .as_deref()
                .unwrap_or(&s[start..=start + 1 + end]),
        );
        anyhow::ensure!(out.len() <= 1024 * 1024, "文件名前缀展开超过 1 MiB");
        s = &rest[end + 1..];
    }
    out.push_str(s);
    Ok(out)
}

/// 接线、旁路和子图展开结束后再处理，数组形式的真实连线不可变成文件名。
pub fn apply(doc: &V, catalog: &V, api: &mut V) -> anyhow::Result<()> {
    let mut core = Vec::new();
    let mut lm = Vec::new();
    let stamp = now();
    for n in api.as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
        let class = text(&n["class_type"]);
        if !supports(class) {
            continue;
        }
        let Some(prefix) = n["inputs"]["filename_prefix"]
            .as_str()
            .filter(|p| p.contains('%'))
        else {
            continue;
        };
        let nodes = if class == LM {
            if lm.is_empty() {
                lm.extend(
                    std::iter::once(doc)
                        .chain(subgraphs(doc))
                        .flat_map(|g| list(&g["nodes"])),
                )
            }
            &lm
        } else {
            if core.is_empty() {
                collect(doc, doc, &mut HashSet::new(), &mut core, 0)
            }
            &core
        };
        n["inputs"]["filename_prefix"] =
            V::String(expand(prefix, nodes, catalog, stamp, class == LM)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn save_date_tokens_and_reserved_patterns() {
        let stamp = Some([2026, 2, 9, 7, 8, 3]);
        assert_eq!(
            expand(
                "画面/%date:yyyy-MM-dd_hh-mm-ss%/%date:yy-M-d_h-m-s%_%width%_%batch_num%_%unknown%",
                &[],
                &V::Null,
                stamp,
                false
            )
            .unwrap(),
            "画面/2026-02-09_07-08-03/26-2-9_7-8-3_%width%_%batch_num%_%unknown%"
        );
    }
    #[test]
    fn save_alias_priority_and_connections() {
        let doc = json!({"nodes":[{"type":"Note","title":"标签","widgets_values":["wrong"]},{"type":"Note","properties":{"Node name for S&R":"标签"},"widgets_values":["甲/乙:\\\n%width%"]}]});
        let mut api = json!({"1":{"class_type":LM,"inputs":{"filename_prefix":"%标签.text%/%不存在.text%"}},"2":{"class_type":"SaveImage","inputs":{"filename_prefix":["7",0]}},"3":{"class_type":"Other","inputs":{"filename_prefix":"%标签.text%"}}});
        let old = api.clone();
        apply(&doc, &V::Null, &mut api).unwrap();
        assert_eq!(
            api["1"]["inputs"]["filename_prefix"],
            "甲_乙___%width%/%不存在.text%"
        );
        assert_eq!(api["2"], old["2"]);
        assert_eq!(api["3"], old["3"]);
    }
}
