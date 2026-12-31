//! 目录字段即使经过 JSON 键排序，旧文件中位置数组的含义也不能改变。
//! 只比较类型、数量和内存中的结果。测试不会提交任务或输出用户工作流。
use super::*;

#[test]
fn input_order_missing_injected_and_duplicate_fields() {
    let mut m = json!({
        "input":{"required":{"extra":["INT"],"z":["FLOAT"],"x":["STRING"]},
                 "optional":{"b":["BOOLEAN"],"a":["INT"]},"hidden":{"meta":"PROMPT"}},
        "input_order":{"required":["x","missing","x","b",null,"z"],"optional":["a","x"]}
    });
    let keys = |m: &V| {
        prompt::fields(m)
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&m), ["x", "z", "a", "extra", "b"]);
    // 旧版目录无显式次序，仍按原始字段依次读必需组和可选组。
    m["input_order"] = V::Null;
    assert_eq!(keys(&m), ["extra", "z", "x", "b", "a"]);
}

#[test]
fn input_order_force_input_and_dynamic_branches() -> Result<()> {
    // 模拟三个字符串控件以及只能连线的布尔口，不推断定制插件的默认值。
    let m = json!({"input":{"required":{
        "audio_bitrate":["STRING"],"output_name":["STRING"],"source_video":["STRING"]},
        "optional":{"keep_original_audio":["BOOLEAN",{"forceInput":true}]}},
        "input_order":{"required":["source_video","output_name","audio_bitrate"],"optional":["keep_original_audio"]},
        "output":[],"output_node":true});
    let cat = json!({"MuxExample":m});
    let api = json!({"1":{"class_type":"MuxExample","inputs":{
        "audio_bitrate":"192k","source_video":"demo.mp4","output_name":"result"}}});
    let restored = crate::api_import::restore(&api, &cat)?;
    let n = &restored["nodes"][0];
    assert_eq!(n["inputs"][0]["name"], "keep_original_audio");
    assert_eq!(n["widgets_values"], json!(["demo.mp4", "result", "192k"]));
    assert_eq!(
        prompt::compile(&restored, &cat)?["1"]["inputs"],
        api["1"]["inputs"]
    );

    let d = json!({"input":{"required":{
        "a":["FLOAT",{"default":0.25}],
        "mode":["COMFY_DYNAMICCOMBO_V3",{"options":[
            {"key":"video","inputs":{"required":{"rate":["INT",{"default":24}]}}},
            {"key":"still","inputs":{"required":{"width":["INT",{"default":512}]}}}
        ]}]
    }},"input_order":{"required":["mode","a"]},"output":[]});
    let mut node = prompt::create("DynamicExample", &d, [0., 0.]);
    let keys = prompt::names(&node, &d);
    assert_eq!(keys, ["mode", "mode.rate", "a"]);
    assert_eq!(node["widgets_values"], json!(["video", 24, 0.25]));
    node["widgets_values"][0] = json!("still");
    crate::dynamic::rebuild(&mut node, &d, &keys)?;
    assert_eq!(prompt::names(&node, &d), ["mode", "mode.width", "a"]);
    assert_eq!(node["widgets_values"], json!(["still", 512, 0.25]));
    Ok(())
}

#[test]
fn input_order_nested_saved_ports() -> Result<()> {
    let m = json!({"input":{"required":{"mode":["COMFY_DYNAMICCOMBO_V3",{"options":[
        {"key":"on","inputs":{"required":{"a":["INT"],"z":["FLOAT"]}}}
    ]}]}}});
    let mut n = json!({"type":"Nested","widgets_values":["on",0.75,42],"inputs":[
        {"name":"mode.z","widget":{"name":"mode.z"}},
        {"name":"mode.a","widget":{"name":"mode.a"}}
    ]});
    let keys = prompt::names(&n, &m);
    assert_eq!(keys, ["mode", "mode.z", "mode.a"]);
    crate::dynamic::rebuild(&mut n, &m, &keys)?;
    assert_eq!(n["widgets_values"], json!(["on", 0.75, 42]));
    let mut explicit = m.clone();
    explicit["input"]["required"]["mode"][1]["options"][0]["input_order"] =
        json!({"required":["a","z"]});
    assert_eq!(prompt::names(&n, &explicit), ["mode", "mode.a", "mode.z"]);
    // 重复或残缺的端口不足以恢复原始顺序。
    n["inputs"][1] = n["inputs"][0].clone();
    assert_eq!(prompt::names(&n, &m), ["mode", "mode.a", "mode.z"]);
    n["inputs"].as_array_mut().unwrap().truncate(1);
    assert_eq!(prompt::names(&n, &m), ["mode", "mode.a", "mode.z"]);
    Ok(())
}

#[test]
fn input_order_canvas_pointer_and_undo() -> Result<()> {
    let ctx = Context::default();
    let mut a = App::new(parse(crate::SAMPLE)?, None, String::new());
    a.use_snapshot(json!({"EmptyImage":{
        "input":{"required":{"batch_size":["INT",{"min":1}],"color":["INT"],"height":["INT"],"width":["INT",{"min":1}]}},
        "input_order":{"required":["width","height","batch_size","color"]},"output":["IMAGE"]
    }}))?;
    a.edit()["nodes"][0]["widgets_values_named"] =
        json!({"batch_size":1,"color":1645127,"height":512,"width":768});
    let original = a.doc.clone();
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let p = egui::pos2(24., 37.) * a.canvas.zoom + a.canvas.offset;
    gesture(&ctx, &mut a, p, p);
    let mut expected = original.clone();
    expected["nodes"][0]["widgets_values"][0] = json!(767);
    expected["nodes"][0]["widgets_values_named"]["width"] = json!(767);
    assert_eq!(a.doc, expected);
    a.history(false);
    assert_eq!(a.doc, original);
    Ok(())
}

/// 目录重新连接时，同一节点的字段次序可能变化。沿用旧布局会让
/// 插座、箭头与点击修改落到不同字段。切换前后都不改工作流本身。
#[test]
fn panel_catalog_rebuilds_widget_positions() -> Result<()> {
    let ctx = Context::default();
    let mut a = App::new(parse(crate::SAMPLE)?, None, String::new());
    let original = a.doc.clone();
    let mut m = json!({"EmptyImage":{
        "input":{"required":{"batch_size":["INT"],"color":["INT"],"height":["INT"],"width":["INT"]}},
        "input_order":{"required":["width","height","batch_size","color"]},"output":["IMAGE"]
    }});
    a.use_snapshot(m.clone())?;
    let points = |a: &App| {
        let g = a.geometry.as_ref().unwrap();
        [
            g.socket_position(0, false, 0).unwrap(),
            g.socket_position(0, false, 1).unwrap(),
        ]
    };
    tick(&ctx, &mut a, vec![]);
    let before = points(&a);
    assert!(before[0].y < before[1].y);
    m["EmptyImage"]["input_order"]["required"] = json!(["height", "width", "batch_size", "color"]);
    a.event(&ctx, Event::Catalog(m));
    assert!(a.geometry.is_none());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(points(&a), [before[1], before[0]]);
    assert_eq!(a.doc, original);
    assert!(a.undo.is_empty());
    Ok(())
}

#[test]
#[ignore = "隔离目录及可选本机工作流，只读检查"]
fn input_order_real_catalog() -> Result<()> {
    let live = backend::catalog(&std::env::var("BETTER_CUI_TEST_SERVER")?)?;
    let mut sorted = live.clone();
    sorted.sort_all_objects();
    let mut reordered = 0;
    for (name, meta) in live.as_object().unwrap() {
        let other = &sorted[name];
        let fields = |m: &V| {
            prompt::fields(m)
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>()
        };
        let raw = |m: &V| {
            ["required", "optional"]
                .into_iter()
                .flat_map(|group| {
                    m["input"][group]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(k, _)| k.clone())
                })
                .collect::<Vec<_>>()
        };
        reordered += usize::from(raw(meta) != raw(other));
        ensure!(
            fields(meta) == fields(other),
            "声明中的输入顺序丢失，节点 {name}"
        );
    }
    // 对真实文件核对每个控件的名称和位置。生成文件名与随机提示词可能随时
    // 变化，所以比较这些副作用之前的编译结果，另计完整执行图通过数。
    let (mut files, mut scopes, mut nodes, mut ready, mut exported) = (0, 0, 0, 0, 0);
    if let Some(root) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        for file in std::fs::read_dir(root)? {
            let path = file?.path();
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let doc = load(&path)?;
            files += 1;
            for g in std::iter::once(&doc).chain(subgraphs(&doc)) {
                scopes += 1;
                for n in list(&g["nodes"]) {
                    let keys = |cat: &V| prompt::names(n, crate::controls::editor_meta(n, cat));
                    ensure!(
                        keys(&live) == keys(&sorted),
                        "控件顺序不同，文件 {files} 画布 {scopes}"
                    );
                    nodes += 1;
                }
            }
            let compiled = |cat: &V| -> Result<V> {
                let migrated = crate::subgraph::proxy::migrate(&doc, cat)?;
                prompt::compile_nodes(&migrated, cat)
            };
            match (compiled(&live), compiled(&sorted)) {
                (Ok(a), Ok(b)) => {
                    ensure!(a == b, "执行参数不同，文件 {files}");
                    exported += 1;
                }
                (Err(_), Err(_)) => {}
                _ => anyhow::bail!("导出状态不同，文件 {files}"),
            }
            let ok = prompt::compile(&doc, &sorted).is_ok();
            ensure!(
                prompt::compile(&doc, &live).is_ok() == ok,
                "编译状态不同，文件 {files}"
            );
            ready += usize::from(ok);
        }
    }
    println!(
        "input_order types={} reordered={reordered} files={files} scopes={scopes} nodes={nodes} params_match={exported} compiled={ready} submitted=0",
        live.as_object().unwrap().len()
    );
    Ok(())
}
