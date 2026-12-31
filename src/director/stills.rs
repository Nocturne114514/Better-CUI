//! H3 v5 首尾帧。shots 决定镜头内容，每次提交同时派生执行段和旧版关键帧。
//! 与批量生成不同，界面保留输入的十分位秒数，帧数对齐不会反过来改写时长。
use super::*;
use std::collections::{HashMap, HashSet};

pub(super) const MODE: &str = "fl2v";
const RUN: &str = "better_cui_h3_fl2v_run";

fn seconds_value(s: f64) -> V {
    if s.fract() == 0. {
        json!(s as u64)
    } else {
        json!(s)
    }
}

pub(super) fn span(sec: f64, fps: f64) -> (usize, f64) {
    // newFl2vShot 在 24 fps 范围内保存时长，再按项目帧率限制推理长度。
    let max = |rate: f64| {
        let mut ticks = (5120. / rate).round();
        while ticks > 1. && grid(ticks / 10., rate) > 512 {
            ticks -= 1.;
        }
        ticks / 10.
    };
    let sec = ((sec * 10.).round() / 10.).clamp(0.2, max(24.));
    let min = (50. / fps).round() / 10.;
    let frames = grid(sec.clamp(if min == 0. { 0.2 } else { min }, max(fps)), fps);
    (frames.min(512), sec)
}

fn picture(source: &V) -> V {
    let name = source
        .as_str()
        .unwrap_or_else(|| text(&source["imageFile"]))
        .trim();
    if name.is_empty() {
        return V::Null;
    }
    json!({"imageFile":name,"width":source["width"].as_u64().unwrap_or(0),"height":source["height"].as_u64().unwrap_or(0)})
}

pub(super) fn new_clip(fps: f64) -> Clip {
    let (frames, seconds) = span(5., fps);
    Clip {
        item: json!({"id":fresh_id(),"prompt":"","negativePrompt":"bad video",
        "durationSec":5,"startImage":null,"endImage":null,"continuityFromPrev":true}),
        workspace: json!({}),
        frames,
        seconds,
        enabled: true,
    }
}

/// 有首尾两张时兼容层生成两个相邻范围。仅有尾图时保留 endOnly，
/// 旧版看到 isStartFrame 和 isEndFrame 同时为真也不会误用为同图首尾。
fn mirrors(shot: &V, start: usize, frames: usize) -> (V, Vec<V>) {
    let first = &shot["startImage"];
    let last = &shot["endImage"];
    let has_first = !first.is_null();
    let has_last = !last.is_null();
    let empty = json!({"imageFile":"","width":0,"height":0});
    let source = if has_first { first } else { &empty };
    let mut seg = json!({"id":shot["id"],"start":start,"length":frames,"frameCount":frames,"durationSec":shot["durationSec"],
        "prompt":shot["prompt"],"negativePrompt":shot["negativePrompt"],"continuityFromPrev":shot["continuityFromPrev"],
        "isStartFrame":has_first,"isEndFrame":has_last,"genImage":source,"endImage":last,"taskType":"","refs":[]});
    // 执行段只存图片名和尺寸；扩展数据保留在镜头中的图片引用中。
    if has_first {
        seg["genImage"] = picture(first);
    }
    if has_last {
        seg["endImage"] = picture(last);
    }
    let key = |image: &V, suffix: &str, offset: usize, len: usize| {
        json!({"id":format!("{}{suffix}",text(&shot["id"])),"imageFile":image["imageFile"],
            "width":image["width"],"height":image["height"],"start":start+offset,"length":len,
            "frameCount":len,"durationSec":shot["durationSec"],"prompt":if suffix=="_e"{""}else{text(&shot["prompt"])},
            "negativePrompt":shot["negativePrompt"],"isStartFrame":suffix!="_e","isEndFrame":suffix=="_e"})
    };
    let keys = match (has_first, has_last) {
        (true, true) => {
            let tail = frames.saturating_sub((frames / 2).max(5)).max(5);
            let head = frames - tail;
            vec![key(first, "_s", 0, head), key(last, "_e", head, tail)]
        }
        (false, true) => {
            let mut end = key(last, "", 0, frames);
            end["isEndFrame"] = json!(true);
            end["endOnly"] = json!(true);
            vec![end]
        }
        _ => vec![key(source, "", 0, frames)],
    };
    (seg, keys)
}

/// 只覆盖协议字段。保存时跟随镜头 ID 携带插件扩展，排序后不会串到别的镜头。
fn merge(old: &V, known: V) -> V {
    let mut result = old.as_object().cloned().unwrap_or_default();
    if let V::Object(fields) = known {
        result.extend(fields);
    }
    V::Object(result)
}

fn matches_fields(old: &V, known: &V) -> bool {
    known.as_object().is_some_and(|fields| {
        fields
            .iter()
            .all(|(k, v)| old[k] == *v || v.is_number() && v.as_f64() == old[k].as_f64())
    })
}

fn clip(item: &V, idx: usize, fps: f64) -> Result<Clip> {
    ensure!(
        item["id"].as_str().is_some_and(|s| !s.is_empty())
            && item["prompt"].is_string()
            && item["negativePrompt"].is_string()
            && item["continuityFromPrev"].is_boolean(),
        "第 {} 个镜头参数不完整",
        idx + 1
    );
    for k in ["startImage", "endImage"] {
        let p = &item[k];
        ensure!(
            p.is_null()
                || p.is_object()
                    && !picture(p).is_null()
                    && p["width"].is_u64()
                    && p["height"].is_u64(),
            "首尾帧图片描述不完整"
        );
    }
    let seconds = item["durationSec"].as_f64().context("缺少镜头时长")?;
    let (frames, sec) = span(seconds, fps);
    ensure!(sec == seconds, "镜头时长超出范围");
    Ok(Clip {
        item: item.clone(),
        workspace: json!({}),
        frames,
        seconds,
        enabled: true,
    })
}

pub(super) fn read(idx: usize, v: &V, root: V, fps: f64) -> Result<Editor> {
    let shots = list(&root["shots"]);
    ensure!(
        root["version"] == 5
            && root["timelineMode"] == MODE
            && !shots.is_empty()
            && shots.len() <= 4096
            && shots.len() == list(&root["segments"]).len(),
        "首尾帧工作区不完整"
    );
    let selective = root["runSelectEnabled"] == true && shots.len() > 1;
    let mut clips = Vec::with_capacity(shots.len());
    let mut ids = HashSet::new();
    let (mut start, mut key_index) = (0, 0);
    for (i, item) in shots.iter().enumerate() {
        let mut c = clip(item, i, fps)?;
        let (seg, keys) = mirrors(item, start, c.frames);
        ensure!(
            ids.insert(&item["id"]) && matches_fields(&root["segments"][i], &seg),
            "镜头 {} 与执行分段不一致",
            i + 1
        );
        for key in keys {
            let actual = &root["keyframes"][key_index];
            ensure!(
                matches_fields(actual, &key) && actual["endOnly"] == key["endOnly"],
                "第 {} 个关键帧与镜头不一致",
                key_index + 1
            );
            key_index += 1;
        }
        c.workspace = root["segments"][i].clone();
        c.enabled = !selective || list(&root["runSelection"]).contains(&json!(i));
        start += c.frames;
        clips.push(c);
    }
    ensure!(
        key_index == list(&root["keyframes"]).len()
            && root["totalFrames"] == start
            && start <= LIMIT,
        "首尾帧总长或关键帧数量不一致"
    );
    Ok(Editor {
        idx,
        original: v[TRACK].clone(),
        root,
        task: MODE.to_owned(),
        fps,
        clips,
        selected: 0,
        selective,
        drag: None,
        cut_frame: None,
        duration_draft: None,
        dirty: false,
        error: String::new(),
        pictures: Default::default(),
        reel: Default::default(),
    })
}

fn save(node: &mut V, mut t: V, clips: &[Clip], selective: bool) -> Result<()> {
    let mut shots = Vec::new();
    let mut segments = Vec::new();
    let mut keyframes = Vec::new();
    let mut selection = Vec::new();
    let mut offset = 0;
    let mut ticks = 0u64;
    let old: HashMap<_, _> = list(&t["keyframes"])
        .iter()
        .map(|k| (text(&k["id"]), k))
        .collect();
    for (i, c) in clips.iter().enumerate() {
        let mut shot = c.item.clone();
        if i == 0 {
            shot["continuityFromPrev"] = json!(false);
        }
        if text(&shot["negativePrompt"]).is_empty() {
            shot["negativePrompt"] = json!("bad video");
        }
        shot["durationSec"] = seconds_value(c.seconds);
        ticks += (c.seconds * 10.).round() as u64;
        let (seg, keys) = mirrors(&shot, offset, c.frames);
        for k in keys {
            let mut saved = merge(old.get(text(&k["id"])).copied().unwrap_or(&V::Null), k);
            if saved["isEndFrame"] != true || saved["isStartFrame"] != true {
                saved.as_object_mut().unwrap().remove("endOnly");
            }
            keyframes.push(saved);
        }
        segments.push(merge(&c.workspace, seg));
        shots.push(shot);
        offset += c.frames;
        if selective && c.enabled {
            selection.push(i);
        }
    }
    ensure!(!selective || !selection.is_empty(), "请至少选择一个镜头");
    ensure!(offset <= LIMIT, "总长不能超过 100000 帧");
    t["shots"] = V::Array(shots);
    t["segments"] = V::Array(segments);
    t["keyframes"] = V::Array(keyframes);
    t["runSelectEnabled"] = json!(selective);
    t["runSelection"] = json!(selection);
    t["durationSec"] = seconds_value(ticks as f64 / 10.);
    t["totalFrames"] = json!(offset);
    let data = t.to_string();
    ensure!(data.len() <= 8 * 1024 * 1024, "时间线超过 8 MiB");
    node["widgets_values"][TRACK] = V::String(data);
    node["widgets_values"][TOTAL] = json!(offset);
    Editor::read(0, node)?;
    crate::prompt::sync_named(node, &META);
    Ok(())
}

pub(super) fn apply(editor: &Editor, n: &V) -> Result<Option<V>> {
    let mut out = n.clone();
    save(
        &mut out,
        editor.root.clone(),
        &editor.clips,
        editor.selective,
    )?;
    Ok(Some(out))
}

/// 初次从批量模式进入时，沿用原版的旧格式迁移规则。没有标志的最后一项
/// 属于上一镜头的尾帧，原生成模式的所有片段仍独立保存在 batchWorkspaces。
fn migrate(t: &V, fps: f64) -> Result<Vec<Clip>> {
    let raw = if t["keyframes"].is_array() {
        list(&t["keyframes"])
    } else {
        list(&t["segments"])
    };
    let mut clips = Vec::new();
    let mut entries: Vec<_> = raw.iter().collect();
    entries.sort_by_key(|v| v["start"].as_u64().unwrap_or_default());
    let flags = |i: usize| {
        let s = entries[i];
        let separate = s["breakBefore"] == true;
        let mut start = s["isStartFrame"].as_bool();
        let mut end = s["isEndFrame"].as_bool();
        if start.is_none() && s.get("breakBefore").is_some() {
            start = Some(separate || end == Some(false));
            end = Some(!separate);
        }
        (
            start.unwrap_or(!(i > 0 && i + 1 == entries.len() && !separate && end != Some(false))),
            end.unwrap_or(i > 0 && !separate),
        )
    };
    let image = |s: &V| {
        let p = picture(&s["genImage"]);
        if p.is_null() { picture(s) } else { p }
    };
    for (i, s) in entries.iter().enumerate() {
        let (start, end) = flags(i);
        if !start {
            continue;
        }
        let first = image(s);
        let last = if end && !first.is_null() {
            first.clone()
        } else {
            (i + 1..entries.len())
                .take_while(|j| !flags(*j).0)
                .find(|j| flags(*j).1)
                .map_or(V::Null, |j| image(entries[j]))
        };
        let mut c = new_clip(fps);
        let duration = s["durationSec"]
            .as_f64()
            .unwrap_or_else(|| s["length"].as_f64().map_or(5., |len| len / fps));
        (c.frames, c.seconds) = span(duration, fps);
        if s["id"].is_string() {
            c.item["id"] = s["id"].clone();
        }
        c.item["startImage"] = first;
        c.item["endImage"] = last;
        c.item["prompt"] = json!(text(&s["prompt"]));
        if !text(&s["negativePrompt"]).is_empty() {
            c.item["negativePrompt"] = s["negativePrompt"].clone();
        }
        c.item["continuityFromPrev"] = json!(i > 0 && s["continuityFromPrev"] != false);
        clips.push(c);
    }
    if clips.is_empty() {
        clips.push(new_clip(fps));
    }
    Ok(clips)
}

/// 原版仅在当前会话记住首尾帧选区。节点属性负责跨保存恢复，不进入 API。
pub(super) fn leave(node: &mut V, t: &V) -> Result<()> {
    ensure!(
        node["properties"].is_null() || node["properties"].is_object(),
        "节点属性无法保存首尾帧选区"
    );
    node["properties"][RUN] = json!({"ids":list(&t["shots"]).iter().map(|s|&s["id"]).collect::<Vec<_>>(),
        "enabled":t["runSelectEnabled"],"selection":t["runSelection"]});
    Ok(())
}
pub(super) fn enter(node: &mut V, mut t: V) -> Result<()> {
    let v = &node["widgets_values"];
    let fps = v[6].as_f64().context("帧率无效")?;
    ensure!(
        (1.0..=240.).contains(&fps) && t["video"].is_object() && t["output"].is_object(),
        "首尾帧工作区配置无效"
    );
    ensure!(
        list(&t["videoClips"]).is_empty()
            && text(&t["video"]["videoFile"]).is_empty()
            && text(&t["video"]["fileName"]).is_empty()
            && list(&t["video"]["frames"]).is_empty(),
        "存在未归档的源视频"
    );
    let mut clips = if list(&t["shots"]).is_empty() {
        migrate(&t, fps)?
    } else {
        list(&t["shots"])
            .iter()
            .enumerate()
            .map(|(i, s)| clip(s, i, fps))
            .collect::<Result<Vec<_>>>()?
    };
    let run = node["properties"]
        .as_object_mut()
        .and_then(|p| p.remove(RUN));
    let mut selective = false;
    if let Some(run) = run
        && run["enabled"] == true
        && clips.len() > 1
    {
        selective = true;
        let selected: HashSet<_> = list(&run["selection"])
            .iter()
            .filter_map(|v| v.as_u64())
            .map(|i| &run["ids"][i as usize])
            .collect();
        for c in &mut clips {
            c.enabled = selected.contains(&c.item["id"]);
        }
    }
    t["version"] = json!(5);
    t["timelineMode"] = json!(MODE);
    t["editMode"] = json!("segment");
    t["global"]["taskType"] = node["widgets_values"][0].clone();
    t["output"]["mode"] = json!("fixed");
    t["video"]["frameMap"] = json!([]);
    save(node, t, &clips, selective)
}

// 编译器和浏览器只接收合成示例。缺失镜头、帧标记矛盾等应在修改前明确拒绝。
#[cfg(test)]
mod tests {
    use super::*;

    fn mode(n: &V, key: &str) -> Result<V> {
        let mut next = n.clone();
        next["widgets_values"][0] = crate::prompt::options(crate::prompt::spec(&META, "task_type"))
            .iter()
            .find(|v| text(v).split_whitespace().next() == Some(key))
            .context("任务名缺失")?
            .clone();
        sync(n, &mut next)?;
        Ok(next)
    }

    #[test]
    fn director_stills_roundtrip() -> Result<()> {
        let mut doc = crate::graph::parse(include_str!("../../examples/director.json"))?;
        let initial = mode(&doc["nodes"][0], MODE)?;
        let mut e = Editor::read(0, &initial)?;
        assert_eq!(e.total(), 214);
        assert!(e.apply(&initial)?.is_none());
        e.add();
        for (i, (id, sec, title)) in [
            ("dual", 5.1, "灯塔与晨雾"),
            ("last", 3.5, "帆船入港"),
            ("first", 7., "夕阳映在海面上"),
        ]
        .into_iter()
        .enumerate()
        {
            e.selected = i;
            e.resize(sec);
            let s = &mut e.clips[i].item;
            s["id"] = json!(id);
            s["prompt"] = json!(title);
            s["continuityFromPrev"] = json!(i > 0);
            if i != 1 {
                s["startImage"] = json!({"imageFile":"coast-start.png","width":640,"height":480});
            }
            if i != 2 {
                s["endImage"] = json!({"imageFile":"coast-end.png","width":768,"height":512});
            }
        }
        e.selective = true;
        e.clips[1].enabled = false;
        let edited = e.apply(&initial)?.unwrap();
        let root = Editor::read(0, &edited)?.root;
        assert_eq!(root["totalFrames"], 389);
        assert_eq!(root["durationSec"], 15.6);
        assert_eq!(root["keyframes"][1]["start"], 62);
        assert_eq!(root["keyframes"][2]["endOnly"], true);
        assert_eq!(root["segments"][1]["isStartFrame"], false);
        assert_eq!(root["runSelection"], json!([0, 2]));
        let batch = mode(&edited, "t2v")?;
        let back = mode(&batch, MODE)?;
        assert_eq!(Editor::read(0, &back)?.root, root);
        let mut changed = edited.clone();
        changed["widgets_values"][6] = json!(30);
        changed["widgets_values"][1] = json!("海岸旅行");
        sync(&edited, &mut changed)?;
        let next = Editor::read(0, &changed)?;
        assert_eq!(next.root["global"]["prompt"], "海岸旅行");
        assert_eq!(next.root["shots"][0]["durationSec"], 5.1);
        assert_eq!(next.clips[0].frames, 158);
        let mut bad = root.clone();
        bad["keyframes"][2]["endOnly"] = json!(false);
        let mut stale = edited.clone();
        stale["widgets_values"][TRACK] = json!(bad.to_string());
        assert!(Editor::read(0, &stale).is_err());
        assert!(mode(&stale, "v2v").is_err());
        let mut e = Editor::read(0, &edited)?;
        e.duplicate();
        e.transfer(3);
        e.selected = 0;
        e.remove();
        let moved = e.apply(&edited)?.unwrap();
        let check = Editor::read(0, &moved)?;
        assert_eq!(check.root["keyframes"][0]["endOnly"], true);
        assert_eq!(check.root["runSelection"], json!([1, 2]));
        if let Some(folder) = std::env::var_os("BETTER_CUI_DIRECTOR_FIXTURE") {
            let mut cases = vec![];
            for n in [initial, edited, back, changed, moved] {
                doc["nodes"][0] = n;
                cases.push(doc.clone());
            }
            crate::graph::write_new_json(
                &std::path::PathBuf::from(folder).join("stills.json"),
                &V::Array(cases),
            )?;
        }
        Ok(())
    }
}
