//! 只把仓库合成图交给 18189。对照原版的保存路径与实际返回的字节，
//! 不依赖截图判定工作流写入成功，也不触发操作系统通知。
use super::*;
use crate::filename::{self, LM, NOTIFY};

const DEMO: &str = include_str!("../../examples/save.json");

#[test]
fn save_lm_offline_fields_and_linked_visibility() -> Result<()> {
    let mut g = parse(DEMO)?;
    let n = &mut g["nodes"][5];
    let m = crate::controls::editor_meta(n, &V::Null);
    let fields = prompt::names(n, m);
    assert_eq!(fields.len(), 11);
    assert_eq!(fields[4], "webp_method");
    assert_eq!(fields[5], "jpeg_subsampling");
    for format in ["jpeg", "png", "webp"] {
        n["widgets_values"][1] = json!(format);
        assert_eq!(
            filename::hidden(n, &fields, "webp_method"),
            format != "webp"
        );
        assert_eq!(
            filename::hidden(n, &fields, "jpeg_subsampling"),
            format != "jpeg"
        );
    }
    n["inputs"][6]["link"] = json!(99);
    assert!(!filename::hidden(n, &fields, "jpeg_subsampling"));
    assert_eq!(n["widgets_values"][4], 5);
    Ok(())
}

#[test]
#[ignore = "需要独立 ComfyUI 的保存插件和字面量节点"]
fn save_upstream_formats() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "只允许隔离测试服务");
    let m = backend::catalog(&base)?;
    let mut g = parse(DEMO)?;
    verify_links(&g)?;
    assert_eq!(g["nodes"][6]["type"], NOTIFY);
    for (format, embedded) in [
        ("png", true),
        ("jpeg", false),
        ("webp", false),
        ("webp", true),
    ] {
        g["nodes"][5]["widgets_values"][1] = json!(format);
        g["nodes"][5]["widgets_values"][6] = json!(embedded);
        g["nodes"][6]["widgets_values"][1] = if embedded {
            json!("always")
        } else {
            json!("on empty queue")
        };
        let before = g.clone();
        let api = prompt::compile(&g, &m)?;
        assert_eq!(before, g);
        assert_eq!(api["6"]["class_type"], LM);
        let prefix = text(&api["6"]["inputs"]["filename_prefix"]);
        assert!(
            prefix.starts_with("Better-CUI/LM-")
                && prefix.ends_with("-768-%batch_num%")
                && !prefix.contains("%date:")
        );
        let mut images = vec![];
        let mut alerts = vec![];
        let mut job = String::new();
        backend::execute(&base, &g, &api, |ev| match ev {
            Event::Queued(id) => job = id,
            Event::Notification(msg) => alerts.push(msg),
            Event::Output(id, img, original, _) if id == "6" => {
                assert_eq!(img.resolution(), [768, 512]);
                images.push(original);
            }
            _ => {}
        })?;
        assert_eq!(alerts, ["已保存渐变图"]);
        assert_eq!(images.len(), 1);
        let image = &images[0];
        let ext = if format == "jpeg" { "jpg" } else { format };
        assert_eq!(image.extension, ext);
        let h = backend::get(&backend::http(), &format!("{base}/history/{job}"))?;
        let file = &h[&job]["outputs"]["6"]["images"][0];
        assert_eq!(file["subfolder"], "Better-CUI");
        assert!(
            text(&file["filename"])
                .starts_with(&prefix.replace("%batch_num%", "0")["Better-CUI/".len()..])
        );
        let dir = tempfile::tempdir()?;
        let dest = dir.path().join(format!("output.{ext}"));
        image.save(&dest)?;
        if embedded {
            assert_eq!(load(&dest)?, g);
        } else {
            assert!(load(&dest).is_err())
        }
        println!("save_format={format} embedded={embedded} prefix=match alerts=1 returned=768x512");
    }
    // 直接把两张合成图送到保存节点，确认按返回顺序追加而非覆盖第一张。
    g["nodes"][0]["widgets_values"][2] = json!(2);
    g["nodes"][5]["widgets_values"][1] = json!("png");
    g["nodes"][5]["widgets_values"][0] = json!("Better-CUI/LM-pair-%batch_num%");
    connect(&mut g, (0, 0), (5, 0))?;
    let api = prompt::compile(&g, &m)?;
    let mut batch = Vec::new();
    let mut job = String::new();
    backend::execute(&base, &g, &api, |e| match e {
        Event::Queued(id) => job = id,
        Event::Output(id, _, src, append) if id == "6" => batch.push((src, append)),
        _ => {}
    })?;
    let history = backend::get(&backend::http(), &format!("{base}/history/{job}"))?;
    let files = list(&history[&job]["outputs"]["6"]["images"]);
    assert_eq!(batch.len(), 2);
    assert_eq!(files.len(), 2);
    for (i, (source, append)) in batch.iter().enumerate() {
        assert_eq!(*append, i > 0);
        assert!(text(&files[i]["filename"]).starts_with(&format!("LM-pair-{i}_")));
        assert_eq!(load(&source.path)?, g);
    }
    println!("save_batch=2 order=match embedded=2");
    // ComfyLiterals 的数字编辑器保存字符串，保留前导零和小数位。
    for (class, number) in [("Int", "0007"), ("Float", "0.750"), ("String", "示例文本")] {
        let mut doc =
            json!({"version":0.4,"nodes":[],"links":[],"last_link_id":0,"last_node_id":0});
        let mut literal = prompt::create(class, &m[class], [0., 0.]);
        literal["widgets_values"][0] = json!(number);
        insert(&mut doc, literal)?;
        insert(&mut doc, prompt::create(NOTIFY, &m[NOTIFY], [360., 0.]))?;
        connect(&mut doc, (0, 0), (1, 0))?;
        let api = prompt::compile(&doc, &m)?;
        let mut hits = 0;
        backend::execute(&base, &doc, &api, |event| {
            if matches!(event, Event::Notification(_)) {
                hits += 1
            }
        })?;
        assert_eq!(hits, 1);
        println!("save_literal={class} alerts={hits}");
    }
    Ok(())
}

/// 用户目录只做内存编译，不访问输入素材，不向服务发送工作流或路径。
#[test]
fn save_local_templates() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let mut count = 0;
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&path)?;
        for n in std::iter::once(&doc)
            .chain(subgraphs(&doc))
            .flat_map(|g| list(&g["nodes"]))
        {
            let meta = crate::controls::editor_meta(n, &V::Null);
            let names = prompt::names(n, meta);
            let Some(i) = names.iter().position(|s| s == "filename_prefix") else {
                continue;
            };
            let original = prompt::value(&n["widgets_values"], i, "filename_prefix");
            if !text(&original).contains("%date:yyyy-MM-dd%") {
                continue;
            }
            let mut api =
                json!({"test":{"class_type":n["type"],"inputs":{"filename_prefix":original}}});
            filename::apply(&doc, &V::Null, &mut api)?;
            ensure!(
                !text(&api["test"]["inputs"]["filename_prefix"]).contains("%date:yyyy-MM-dd%"),
                "日期未展开"
            );
            count += 1;
        }
    }
    println!("save_local date_templates={count} submitted=0");
    Ok(())
}

/// 先排慢任务，在它返回后端 ID 后立即排第二项，两者都只在队列清空时通知。
/// 第一项完成时第二项尚在运行，不能把第一项的通知推迟到两项都结束再送达。
#[test]
#[ignore = "隔离保存插件和队列标记节点"]
fn save_upstream_queue_notifications() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "需要隔离服务");
    let m = backend::catalog(&base)?;
    ensure!(
        m["BetterTestQueueMarker"].is_object(),
        "需要独立队列标记节点"
    );
    let mut g = json!({"version":0.4,"nodes":[],"links":[],"last_link_id":0,"last_node_id":0});
    for class in ["BetterTestQueueMarker", NOTIFY] {
        insert(&mut g, prompt::create(class, &m[class], [0., 0.]))?;
    }
    connect(&mut g, (0, 0), (1, 0))?;
    g["nodes"][0]["widgets_values"] = json!(["等待", 1300]);
    g["nodes"][1]["widgets_values"] = json!(["队列清空", "on empty queue"]);
    let api = prompt::compile(&g, &m)?;
    let (tx, rx) = mpsc::channel::<()>();
    let run = |first: bool| -> Result<usize> {
        let mut alerts = 0;
        backend::execute(&base, &g, &api, |e| match e {
            Event::Queued(_) if first => {
                let _ = tx.send(());
            }
            Event::Notification(body) => {
                assert_eq!(body, "队列清空");
                alerts += 1;
            }
            _ => {}
        })?;
        Ok(alerts)
    };
    std::thread::scope(|scope| -> Result<()> {
        let one = scope.spawn(|| run(true));
        rx.recv_timeout(Duration::from_secs(10))?;
        let two = run(false)?;
        assert_eq!((one.join().unwrap()?, two), (0, 1));
        Ok(())
    })?;
    println!("save_queue busy=0 empty=1");
    Ok(())
}
