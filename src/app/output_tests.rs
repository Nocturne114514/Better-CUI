//! 只有内置的合成示例可以入队。本机文件按结构筛选，只在内存中编译。
//! UI 回归通过真实的按下、释放事件勾选端口并核对一次撤销。
use super::{
    tests::{gesture, text_control, tick},
    *,
};
use egui::Context;
const EXAMPLE: &str = include_str!("../../examples/preview-ports.json");
const BASE: &str = "http://127.0.0.1:18189";

pub(super) fn click(ctx: &Context, app: &mut App, label: &str) {
    for _ in 0..4 {
        tick(ctx, app, vec![])
    }
    let at = text_control(ctx, app, label, 395.);
    gesture(ctx, app, at, at)
}

/// 通过真实点击确认离线目录可以勾选与定位，无法从对话框触发提交。
#[test]
fn partial_check_offline_clicks() -> Result<()> {
    let ctx = Context::default();
    let doc = parse(include_str!("../../examples/branch-check.json"))?;
    let mut a = App::new(doc.clone(), None, String::new());
    a.use_snapshot(serde_json::from_str(include_str!(
        "../../scripts/compat/branch-catalog.json"
    ))?)?;
    a.check_branches()?;
    click(&ctx, &mut a, "全选可编译项");
    click(&ctx, &mut a, "运行 1 项");
    assert!(a.branch_check.is_some() && !a.working() && a.runs.is_empty());
    click(&ctx, &mut a, "清空");
    click(&ctx, &mut a, "运行 0 项");
    click(&ctx, &mut a, "查找缺失节点");
    assert!(a.finder.is_some() && a.branch_check.is_none());
    assert!(a.doc == doc && a.undo.is_empty());
    Ok(())
}

fn sample() -> Result<App> {
    let mut a = App::new(parse(EXAMPLE)?, None, String::new());
    a.catalog = json!({
        "PrimitiveStringMultiline":{"input":{"required":{"value":["STRING",{"multiline":true}]}}},
        "EmptyImage":{},"SolidMask":{},
        "PreviewAny":{"input":{"required":{"source":["*"]}},"output_node":true},
        "MaskToImage":{"input":{"required":{"mask":["MASK"]}},"output":["IMAGE"]},
        "PreviewImage":{"input":{"required":{"images":["IMAGE"]}},"output_node":true}
    });
    Ok(a)
}

#[test]
fn runpath_multi_attach_cancel_and_undo() -> Result<()> {
    let mut a = sample()?;
    let ctx = Context::default();
    let d = a.doc.clone();
    assert!(
        prompt::compile(&d, &a.catalog)
            .unwrap_err()
            .is::<prompt::NoOutput>()
    );
    a.preview_ports();
    click(&ctx, &mut a, "#1  片段 A");
    click(&ctx, &mut a, "取消");
    assert!(a.doc == d && a.undo.is_empty() && a.preview_choices.is_none());
    a.preview_ports();
    click(&ctx, &mut a, "#1  片段 A");
    click(&ctx, &mut a, "#4  蒙版");
    click(&ctx, &mut a, "只接上预览");
    assert_eq!(a.canvas.selected, vec![4, 6]);
    assert_eq!(a.undo.len(), 1);
    assert!(a.runs.is_empty() && !a.busy);
    verify_links(&a.doc)?;
    let api = prompt::compile(&a.doc, &a.catalog)?;
    assert_eq!(api["5"]["inputs"]["source"], json!(["1", 0]));
    assert_eq!(api["6"]["inputs"]["mask"], json!(["4", 0]));
    assert_eq!(api["7"]["inputs"]["images"], json!(["6", 0]));
    for i in 4..7 {
        for j in 0..i {
            assert!(
                !crate::canvas::bounds(&a.doc["nodes"][i])
                    .intersects(crate::canvas::bounds(&a.doc["nodes"][j]))
            );
        }
    }
    let edited = a.doc.clone();
    a.history(false);
    assert_eq!(a.doc, d);
    a.history(true);
    assert_eq!(a.doc, edited);
    Ok(())
}

#[test]
fn runpath_failed_second_port_and_bad_upstream_rollback() -> Result<()> {
    let mut a = sample()?;
    let d = a.doc.clone();
    a.catalog.as_object_mut().unwrap().remove("MaskToImage");
    assert!(a.attach_previews(&[(0, 0), (3, 0)], false).is_err());
    assert_eq!(a.doc, d);
    a.catalog["EmptyImage"] = json!({"input":{"required":{"mandatory":["IMAGE"]}}});
    assert!(a.attach_previews(&[(0, 0), (2, 0)], true).is_err());
    assert!(a.doc == d && a.undo.is_empty() && !a.working());
    a.canvas.prefix = None;
    assert!(a.attach_previews(&[(0, 0)], true).is_err());
    assert_eq!(a.doc, d);
    Ok(())
}

#[test]
fn runpath_stale_offer_does_not_take_focus() -> Result<()> {
    let ctx = Context::default();
    let mut a = sample()?;
    let tab = a.tabs.id();
    a.submitting = Some(jobs::Batch {
        pages: vec![],
        targets: vec![],
        doc: a.doc.clone(),
        remaining: 0,
        front: false,
    });
    let event = || Event::OfferPreviews(0, tab, None, Some("".into()));
    a.doc["nodes"][0]["title"] = json!("Changed");
    a.event(&ctx, event());
    assert!(a.preview_choices.is_none());
    a.add_document(parse(EXAMPLE)?, None);
    a.event(&ctx, event());
    assert!(a.preview_choices.is_none());
    Ok(())
}

/// 只收集服务端确认的真正任务，缺少输出时应只有目录请求。
fn drain(a: &mut App, ctx: &Context) -> Result<Vec<String>> {
    let mut ids = vec![];
    while a.working() {
        let e = a.rx.recv_timeout(Duration::from_secs(25))?;
        if let Event::Run(_, ref msg) = e
            && let Event::Queued(id) = msg.as_ref()
        {
            ids.push(id.clone());
        }
        a.event(ctx, e);
    }
    Ok(ids)
}

#[test]
fn runpath_real_offer_click_and_queue() -> Result<()> {
    if std::env::var("BETTER_CUI_TEST_SERVER").as_deref() != Ok(BASE) {
        return Ok(());
    }
    let mut a = App::new(parse(EXAMPLE)?, None, BASE.into());
    let ctx = Context::default();
    let before = a.doc.clone();
    a.enqueue(false);
    assert!(drain(&mut a, &ctx)?.is_empty());
    ensure!(
        a.preview_choices.is_some(),
        "运行后没有选择器 · {}",
        a.status
    );
    assert!(a.doc == before && a.undo.is_empty() && a.submitting.is_none());
    click(&ctx, &mut a, "#1  片段 A");
    click(&ctx, &mut a, "#3  底色");
    click(&ctx, &mut a, "#4  蒙版");
    click(&ctx, &mut a, "接上并运行");
    let ids = drain(&mut a, &ctx)?;
    ensure!(ids.len() == 1, "新增预览没有入队 · {}", a.status);
    let h = backend::get(&backend::http(), &format!("{BASE}/history/{}", ids[0]))?;
    let entry = &h[&ids[0]];
    // ComfyUI validate_prompt 累积到 set 再转回 list，回执顺序不稳定。
    // 保留数量和重复项校验，只忽略服务端未承诺的排列。
    let mut targets: Vec<_> = list(&entry["prompt"][4]).iter().map(text).collect();
    targets.sort_unstable();
    assert_eq!(targets, ["5", "6", "8"]);
    assert!(entry["prompt"][2].get("2").is_none());
    assert_eq!(entry["prompt"][3]["extra_pnginfo"]["workflow"], a.doc);
    assert_eq!(a.gallery.text["5"], "清晨，窗边的白瓷杯。");
    for id in ["6", "8"] {
        assert_eq!(a.gallery.nodes[id][0].thumb.resolution(), [768, 512]);
    }
    if let Some(out) = std::env::var_os("BETTER_CUI_OUTPUT_CASES") {
        save(&a.doc, &PathBuf::from(out).join("previewed.json"))?;
    }
    a.history(false);
    assert_eq!(a.doc, before);
    println!(
        "runpath_live no_output_submissions=0 accepted=1 targets=5,6,8 omitted=2 text=match images=2 undo=match"
    );
    Ok(())
}

#[test]
fn runpath_local_preview_candidates() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    if std::env::var("BETTER_CUI_TEST_SERVER").as_deref() != Ok(BASE) {
        return Ok(());
    }
    let catalog = backend::catalog(BASE)?;
    let mut c = [0; 6];
    let (mut exported, mut drafts, mut draft_nodes) = (0, 0, 0);
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        c[0] += 1;
        let doc = load(&path)?;
        // 真实文件仅在内存中序列化。比较失败也不将执行图或提示词打印到日志。
        let export = prompt::export_graph(&doc, &catalog);
        match prompt::compile(&doc, &catalog) {
            Ok(result) => {
                // 两次编译可能跨秒。动态文件名前缀读本地时钟，这里只比较
                // 实际执行的节点集合和输出数量。固定样例另做逐字段对照。
                let api = export?;
                let nodes = api.as_object().unwrap();
                let run = result.as_object().unwrap();
                assert!(
                    nodes.len() == run.len()
                        && nodes.iter().all(|(id, n)| run
                            .get(id)
                            .is_some_and(|r| r["class_type"] == n["class_type"]))
                );
                assert_eq!(
                    prompt::output_count(&api, &catalog),
                    prompt::output_count(&result, &catalog)
                );
                exported += 1;
                c[1] += 1;
                continue;
            }
            Err(e) if e.is::<prompt::NoOutput>() => {
                let api = export?;
                assert_eq!(prompt::output_count(&api, &catalog), 0);
                let data = serde_json::to_vec_pretty(&api)?;
                assert!(serde_json::from_slice::<V>(&data)? == api);
                draft_nodes += api.as_object().unwrap().len();
                drafts += 1;
                exported += 1;
                c[2] += 1;
            }
            Err(_) => {
                assert!(export.is_err());
                continue;
            }
        }
        let mut a = App::new(doc.clone(), None, String::new());
        a.catalog = catalog.clone();
        a.prepare_api()?;
        let ctx = Context::default();
        tick(&ctx, &mut a, vec![]);
        a.verify_api_preview()?;
        a.api_dialog = None;
        a.preview_ports();
        let ports = a.preview_choices.as_ref().unwrap().available();
        c[3] += ports.len();
        for &port in &ports {
            a.attach_previews(&[port], false)?;
            verify_links(&a.doc)?;
            c[4] += usize::from(prompt::compile(&a.doc, &catalog).is_ok());
            a.history(false);
            assert!(a.doc == doc);
        }
        if !ports.is_empty() {
            a.attach_previews(&ports, false)?;
            verify_links(&a.doc)?;
            c[5] += usize::from(prompt::compile(&a.doc, &catalog).is_ok());
            a.history(false);
        }
        assert!(a.doc == doc && load(&path)? == doc);
    }
    println!(
        "api_local files={} exported={exported} drafts={drafts} draft_nodes={draft_nodes} submitted=0 written=0",
        c[0]
    );
    println!(
        "runpath_local files={} compiled={} no_output={} choices={} single_compiles={} multi_compiles={} submitted=0",
        c[0], c[1], c[2], c[3], c[4], c[5]
    );
    Ok(())
}

/// 从文件菜单开始操作。在 egui 的剪贴板输出层截获 JSON，不触碰系统剪贴板。
#[test]
fn api_draft_menu_copy_and_cancel() -> Result<()> {
    use crate::app::tests::{gesture, text_control, tick};
    use egui::{
        Context, Event as Input, Modifiers, OutputCommand, PointerButton, Pos2, RawInput, Rect,
    };
    let mut app = sample()?;
    let ctx = Context::default();
    let initial = app.doc.clone();
    app.path = Some(PathBuf::from("本地草稿.json"));
    let edit = app.edit();
    edit["nodes"][0]["widgets_values"][0] = json!("尚未保存的正文");
    let doc = app.doc.clone();
    let expected = prompt::export_graph(&doc, &app.catalog)?;
    assert_eq!(prompt::output_count(&expected, &app.catalog), 0);
    assert_eq!(expected["1"]["inputs"]["value"], "尚未保存的正文");
    for _ in 0..3 {
        tick(&ctx, &mut app, vec![]);
    }
    let file = text_control(&ctx, &mut app, "文件", 0.);
    gesture(&ctx, &mut app, file, file);
    let item = text_control(&ctx, &mut app, "导出 API 格式", 0.);
    gesture(&ctx, &mut app, item, item);
    assert!(app.api_dialog.is_some());
    for _ in 0..3 {
        tick(&ctx, &mut app, vec![]);
    }
    let at = text_control(&ctx, &mut app, "复制 API JSON", 380.);
    let mut copied = vec![];
    for pressed in [true, false] {
        let mut frame = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
                events: vec![
                    Input::PointerMoved(at),
                    Input::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        frame.textures_delta.clear();
        for cmd in frame.platform_output.commands {
            if let OutputCommand::CopyText(s) = cmd {
                copied.push(serde_json::from_str::<V>(&s)?);
            }
        }
    }
    assert_eq!(copied, [expected]);
    click(&ctx, &mut app, "取消");
    assert!(
        app.api_dialog.is_none() && app.undo.is_empty() && app.redo.is_empty() && !app.working()
    );
    assert_eq!(app.path, Some(PathBuf::from("本地草稿.json")));
    assert!(app.doc == doc && app.saved == initial && app.doc != app.saved);
    // 文档或后端目录改变后，旧快照不能继续复制或导出。
    app.prepare_api()?;
    app.event(&ctx, backend::Event::Catalog(app.catalog.clone()));
    assert!(app.api_dialog.is_none());
    app.prepare_api()?;
    app.edit()["nodes"][0]["mode"] = json!(2);
    assert!(app.api_dialog.is_none());
    Ok(())
}

#[test]
fn api_draft_file_and_validation() -> Result<()> {
    let mut app = sample()?;
    let folder = tempfile::tempdir()?;
    let dest = folder.path().join("片段.api.JSON");
    let api = prompt::export_graph(&app.doc, &app.catalog)?;
    crate::graph::write_new_json(&dest, &api)?;
    let old = std::fs::read(&dest)?;
    assert_eq!(serde_json::from_slice::<V>(&old)?, api);
    assert!(crate::graph::write_new_json(&dest, &json!({})).is_err());
    assert!(crate::graph::write_new_json(&folder.path().join("bad.png"), &api).is_err());
    assert_eq!(std::fs::read(&dest)?, old);
    assert_eq!(std::fs::read_dir(folder.path())?.count(), 1);
    assert!(
        prompt::compile(&app.doc, &app.catalog)
            .unwrap_err()
            .is::<prompt::NoOutput>()
    );
    app.attach_previews(&[(0, 0)], false)?;
    let runnable = prompt::compile(&app.doc, &app.catalog)?;
    assert_eq!(runnable, prompt::export_graph(&app.doc, &app.catalog)?);
    assert_eq!(prompt::output_count(&runnable, &app.catalog), 1);
    app.doc["nodes"][4]["mode"] = json!(2);
    assert_eq!(api, prompt::export_graph(&app.doc, &app.catalog)?);
    app.catalog["EmptyImage"] = json!({"input":{"required":{"mandatory":["IMAGE"]}}});
    assert!(app.prepare_api().is_err());
    assert!(
        !prompt::compile(&app.doc, &app.catalog)
            .unwrap_err()
            .is::<prompt::NoOutput>()
    );
    app.catalog.as_object_mut().unwrap().remove("EmptyImage");
    assert!(prompt::export_graph(&app.doc, &app.catalog).is_err());
    assert!(!app.working() && app.api_dialog.is_none());
    Ok(())
}

/// API 文件始终导入新标签。即使源文件是 JSON，普通保存也不能拿它当画布路径。
#[test]
fn api_import_open_edit_paste_undo() -> Result<()> {
    let ctx = Context::default();
    let mut app = sample()?;
    let base = app.doc.clone();
    // 选择器只读取输入。导入需要与真实目录一致的输出类型来还原接线。
    app.catalog["PrimitiveStringMultiline"]["output"] = json!(["STRING"]);
    let cat = app.catalog.clone();
    let mut api = json!({
        "7":{"class_type":"PreviewAny","inputs":{"source":["6",0]},"_meta":{"title":"显示文本"}},
        "6":{"class_type":"PrimitiveStringMultiline","inputs":{"value":"清晨\n海面"},"_meta":{"title":"输入文本"}}
    });
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("片段.api.json");
    crate::graph::write_new_json(&path, &api)?;
    let before = std::fs::read(&path)?;
    app.open(Some(path.clone()))?;
    assert!(app.tab_count() == 2 && app.path.is_none() && app.doc != app.saved);
    assert_eq!(prompt::compile(&app.doc, &cat)?, api);
    let mut node = app.doc["nodes"][0].clone();
    node["widgets_values"][0] = json!("修改正文");
    app.apply_widgets(0, node, &["value".into()])?;
    assert_eq!(
        prompt::compile(&app.doc, &cat)?["6"]["inputs"]["value"],
        "修改正文"
    );
    app.history(false);
    let canvas = dir.path().join("片段.json");
    app.write_document(&canvas)?;
    assert_eq!(prompt::compile(&load(&canvas)?, &cat)?, api);
    assert_eq!(std::fs::read(&path)?, before);
    app.activate(0)?;
    assert_eq!(app.doc, base);
    for _ in 0..3 {
        tick(&ctx, &mut app, vec![]);
    }
    tick(&ctx, &mut app, vec![egui::Event::Paste(api.to_string())]);
    verify_links(&app.doc)?;
    assert_eq!(app.canvas.selected.len(), 2, "{}", app.status);
    assert_eq!(app.undo.len(), 1);
    let output = prompt::compile(&app.doc, &cat)?;
    assert_eq!(output["6"]["inputs"]["source"], json!(["5", 0]));
    app.history(false);
    assert_eq!(app.doc, base);
    api["7"]["inputs"]["source"] = json!(["missing", 0]);
    tick(&ctx, &mut app, vec![egui::Event::Paste(api.to_string())]);
    assert!(app.doc == base && app.undo.is_empty() && app.redo.len() == 1);
    let invalid = dir.path().join("坏连接.json");
    crate::graph::write_new_json(&invalid, &api)?;
    assert!(app.open(Some(invalid)).is_err());
    assert!(app.doc == base && app.tab_count() == 2 && !app.working());
    println!(
        "api_import_ui open=match edit=match save=match paste=match undo=match invalid=unchanged"
    );
    Ok(())
}

/// 只发送内置渐变图，比较原始画布与 API 导入后按同一按钮运行的实际像素。
#[test]
fn api_import_isolated_preview() -> Result<()> {
    if std::env::var("BETTER_CUI_TEST_SERVER").as_deref() != Ok(BASE) {
        return Ok(());
    }
    let cat = backend::catalog(BASE)?;
    let original = parse(crate::SAMPLE)?;
    let api = prompt::compile(&original, &cat)?;
    let imported = crate::api_import::restore(&api, &cat)?;
    assert_eq!(prompt::compile(&imported, &cat)?, api);
    let run = |doc| -> Result<image::RgbImage> {
        let ctx = Context::default();
        let mut app = App::new(doc, None, BASE.into());
        app.start(true);
        super::tests::wait_for_preview(&ctx, &mut app);
        let path = &app.gallery.nodes["6"][0].original.as_ref().unwrap().path;
        Ok(image::load_from_memory(&std::fs::read(path)?)?.to_rgb8())
    };
    let reference = run(original)?;
    assert_eq!(reference.dimensions(), (768, 512));
    assert!(reference == run(imported)?);
    println!("api_import_preview pixels=393216 rgb=match");
    Ok(())
}

/// 真实工作流只在内存副本上接入原生临时输出，再按单路编译、撤销。
/// 不执行任意上游节点，尤其不让原有 SaveVideo 在诊断期间产生文件。
#[test]
fn video_edit_local_ports() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    if std::env::var("BETTER_CUI_TEST_SERVER").as_deref() != Ok(BASE) {
        return Ok(());
    }
    let cat = backend::catalog(BASE)?;
    if !crate::video_edit::preview(&cat) {
        return Ok(());
    }
    let mut a = App::new(super::empty_workflow(), None, String::new());
    a.catalog = cat;
    let (mut files, mut ports, mut compiled) = (0, 0, 0);
    for p in std::fs::read_dir(dir)? {
        let p = p?.path();
        if !p
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let original = load(&p)?;
        files += 1;
        a.doc = original.clone();
        a.invalidate();
        let entire = prompt::compile(&original, &a.catalog).is_ok();
        for (i, n) in list(&original["nodes"]).iter().enumerate() {
            if matches!(n["mode"].as_i64(), Some(2 | 4)) {
                continue;
            }
            for (j, p) in list(&n["outputs"]).iter().enumerate() {
                if p["type"] != "VIDEO" {
                    continue;
                }
                ports += 1;
                a.add_preview(i, j)?;
                let node = &a.doc["nodes"][a.canvas.selected[0]];
                let id = key(&node["id"]);
                assert!(node["type"] == "VideoTrim" && crate::video_edit::full(node));
                match prompt::compile_outputs(&a.doc, &a.catalog, std::slice::from_ref(&id)) {
                    Ok(api) => {
                        let values = &api[&id]["inputs"];
                        assert!(
                            values["trim"]["trim"]["duration"].as_f64() == Some(0.)
                                && values["video"].is_array()
                        );
                        compiled += 1;
                    }
                    Err(_) => assert!(!entire, "原图可编译时，临时视频输出也应可编译"),
                }
                a.history(false);
                assert!(a.doc == original && a.undo.is_empty() && !a.working());
            }
        }
        assert!(load(&p)? == original);
    }
    println!(
        "video_local files={files} video_ports={ports} compiled={compiled} undo=match submitted=0 written=0"
    );
    Ok(())
}
