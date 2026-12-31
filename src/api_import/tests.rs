//! 导入测试只使用合成图写入临时目录。真实工作流始终只读，只记录总数和字段名。
use super::*;

#[test]
fn api_import_local_roundtrip() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let cat = if let Some(file) = std::env::var_os("BETTER_CUI_IMPORT_CATALOG") {
        crate::compat::read_catalog(std::path::Path::new(&file))?
    } else if std::env::var("BETTER_CUI_TEST_SERVER").as_deref() == Ok("http://127.0.0.1:18189") {
        crate::backend::catalog("http://127.0.0.1:18189")?
    } else {
        return Ok(());
    };
    let (mut files, mut exported, mut restored, mut same, mut nodes, mut links) =
        (0, 0, 0, 0, 0, 0);
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        files += 1;
        let doc = load(&path)?;
        let Ok(api) = prompt::export_graph(&doc, &cat) else {
            continue;
        };
        exported += 1;
        let imported = restore(&api, &cat)?;
        verify_links(&imported)?;
        let rects = crate::canvas::Geometry::new(&imported, &cat, &[]).rects;
        for (i, rect) in rects.iter().enumerate() {
            assert!(
                !rects[..i].iter().any(|prior| prior.intersects(*rect)),
                "导入节点重叠"
            );
        }
        restored += 1;
        nodes += list(&imported["nodes"]).len();
        links += list(&imported["links"]).len();
        let again = prompt::export_graph(&imported, &cat)?;
        // 只在内存中比较。先处理扁平化路径与普通 ID 冲突，断言失败时
        // 不把节点名、工作流路径、模型或任何参数展开到控制台。
        let original = api.as_object().unwrap();
        let mut ids: Vec<_> = original.keys().collect();
        ids.sort_by_key(|s| {
            s.parse::<u32>()
                .ok()
                .filter(|n| n.to_string() == **s)
                .unwrap_or(u32::MAX)
        });
        let mapped: HashMap<_, _> = ids
            .into_iter()
            .zip(list(&imported["nodes"]))
            .map(|(s, n)| (s.clone(), key(&n["id"])))
            .collect();
        assert_eq!(again.as_object().unwrap().len(), original.len());
        let mut match_all = true;
        for (id, node) in original {
            let mut expected = node.clone();
            for v in expected["inputs"].as_object_mut().unwrap().values_mut() {
                if v.is_array() {
                    v[0] = json!(mapped[&key(&v[0])]);
                }
            }
            match_all &= again[&mapped[id]] == expected;
        }
        assert!(match_all, "API 重新导出内容不一致");
        same += usize::from(match_all);
    }
    println!(
        "api_import_local files={files} exportable={exported} restored={restored} same={same} nodes={nodes} links={links} overlaps=0 submitted=0 written=0"
    );
    Ok(())
}

fn mini() -> V {
    json!({
        "Source":{"input":{"required":{"value":["STRING",{"multiline":true}]}},"output":["STRING"]},
        "Sink":{"input":{"required":{"text":["STRING",{"forceInput":true}]}},"output_node":true,"output":[]}
    })
}

/// 字面量列表可碰巧与引用同形。子图编号避让还需预留尚未遍历到的普通 ID。
#[test]
fn api_import_collision_and_literal() -> Result<()> {
    let api = json!({
        "2:6":{"class_type":"Source","inputs":{"value":{"__value__":["2_6",0]}}},
        "2_6":{"class_type":"Source","inputs":{"value":"literal"}},
        "2_6_":{"class_type":"Source","inputs":{"value":"other"}},
        "9":{"class_type":"Sink","inputs":{"text":["2:6",0]},"_meta":{"title":"输出"}}
    });
    let c = mini();
    let doc = restore(&api, &c)?;
    assert_eq!(doc["last_node_id"], 9);
    assert_eq!(doc["links"][0], json!([1, "2_6__", 0, 9, 0, "STRING"]));
    let out = prompt::compile(&doc, &c)?;
    assert_eq!(out["2_6__"]["inputs"], api["2:6"]["inputs"]);
    assert_eq!(out["9"]["inputs"]["text"], json!(["2_6__", 0]));
    assert_eq!(out["9"]["_meta"]["title"], "输出");
    Ok(())
}

#[test]
fn api_import_dynamic_and_growing() -> Result<()> {
    let mut cat = mini();
    cat["Choice"] = json!({"input":{"required":{"mode":["COMFY_DYNAMICCOMBO_V3",{"options":[
        {"key":"quick","inputs":{}},{"key":"full","inputs":{"required":{"amount":["INT",{"default":2}]}}}
    ]}],"items":["COMFY_AUTOGROW_V3",{"template":{"prefix":"part","min":1,"max":8,"input":{"required":{"text":["STRING"]}}}}]}},"output":[],"output_node":true});
    let api = json!({
        "1":{"class_type":"Source","inputs":{"value":"A"}},
        "2":{"class_type":"Choice","inputs":{"mode.amount":5,"items.part3":["1",0],"mode":"full","items.part0":["1",0]}}
    });
    let doc = restore(&api, &cat)?;
    let n = &doc["nodes"][1];
    assert!(
        list(&n["inputs"])
            .iter()
            .any(|p| p["name"] == "items.part4" && p["link"].is_null())
    );
    assert_eq!(
        prompt::compile(&doc, &cat)?["2"]["inputs"],
        api["2"]["inputs"]
    );
    Ok(())
}

#[test]
fn api_import_unknown_and_rejected_links() -> Result<()> {
    let cat = mini();
    let mut api = json!({
        "2":{"class_type":"Uninstalled","inputs":{"title":"卡片","strength":0.75},"_meta":{"cnr_id":"plugin","ver":"3"}},
        "3":{"class_type":"Sink","inputs":{"text":["2",3]}}
    });
    let doc = restore(&api, &cat)?;
    assert_eq!(doc["nodes"][0]["widgets_values_named"]["strength"], 0.75);
    assert_eq!(doc["nodes"][0]["properties"]["cnr_id"], "plugin");
    assert_eq!(doc["nodes"][0]["outputs"][3]["links"], json!([1]));
    assert!(prompt::compile(&doc, &cat).is_err());
    for invalid in [
        json!(["4", 0]),
        json!(["2", -1]),
        json!(["2", 99999999]),
        json!(["2"]),
        json!(["3", 0]),
    ] {
        api["3"]["inputs"]["text"] = invalid;
        assert!(restore(&api, &cat).is_err());
    }
    api["2"] = json!({"class_type":"Source","inputs":{"value":"卡片"}});
    api["3"]["inputs"]["text"] = json!(["2", 1]);
    assert!(restore(&api, &cat).is_err());
    Ok(())
}

#[test]
fn api_import_legacy_load_video_upload() -> Result<()> {
    let mut api =
        json!({"1":{"class_type":"LoadVideo","inputs":{"file":"timing.mp4","upload":"image"}}});
    let mut cat = json!({"LoadVideo":{"input":{"required":{"file":["COMBO",{"options":["timing.mp4"],"video_upload":true}]}},"output":["VIDEO"]}});
    let doc = restore(&api, &cat)?;
    assert_eq!(
        doc["nodes"][0]["widgets_values"],
        json!(["timing.mp4", "image"])
    );
    assert_eq!(
        prompt::export_graph(&doc, &cat)?["1"]["inputs"],
        json!({"file":"timing.mp4"})
    );
    cat["LoadVideo"]["input"]["required"]["file"][1]["video_upload"] = json!(false);
    assert!(restore(&api, &cat).is_err());
    cat["LoadVideo"]["input"]["required"]["file"][1]["video_upload"] = json!(true);
    api["1"]["inputs"]["upload"] = json!("unexpected");
    assert!(restore(&api, &cat).is_err());
    Ok(())
}

#[test]
fn legacy_png_preview_is_display_only() -> Result<()> {
    let cat = json!({
        "LoadImage":{"input":{"required":{"image":["COMBO",{"image_upload":true}]}},"output":["IMAGE"]},
        "Source":{"input":{"required":{}},"output":["STRING"]},
        (crate::extensions::SHOW):{"input":{"required":{"text":["STRING",{"forceInput":true}]}},"output":["STRING"]}
    });
    let mut api = json!({
        "1":{"class_type":"LoadImage","inputs":{"image":"demo.png","upload":"image"}},
        "2":{"class_type":"Source","inputs":{}},
        "3":{"class_type":crate::extensions::SHOW,"inputs":{"text":["2",0],"text_1":"B","text_0":"A"}}
    });
    let doc = restore(&api, &cat)?;
    assert_eq!(
        doc["nodes"][0]["widgets_values"],
        json!(["demo.png", "image"])
    );
    assert_eq!(doc["nodes"][2]["widgets_values"], json!([["A", "B"]]));
    let out = prompt::export_graph(&doc, &cat)?;
    assert_eq!(out["1"]["inputs"], json!({"image":"demo.png"}));
    assert_eq!(out["3"]["inputs"], json!({"text":["2",0]}));
    api["3"]["inputs"]["text_3"] = json!("D");
    assert!(restore(&api, &cat).is_err());
    api["3"]["inputs"].as_object_mut().unwrap().remove("text_3");
    api["1"]["inputs"]["upload"] = json!("unknown");
    assert!(restore(&api, &cat).is_err());
    Ok(())
}

#[test]
fn missing_page_plugin_preserves_named_order_and_stays_offline() -> Result<()> {
    let mut api = json!({"1":{"class_type":crate::multiline::JSON_PAGE,
        "inputs":{"seed_override":17,"layout_override":"page","json_text":"{}"}}});
    let doc = restore(&api, &json!({}))?;
    let n = &doc["nodes"][0];
    assert!(crate::multiline::json_page(n));
    assert_eq!(n["widgets_values"], json!(["{}", "page", 17]));
    assert!(prompt::compile(&doc, &json!({})).is_err());
    // 安装插件仅改变目录。未经重新导入，不能把旧占位节点当成可执行节点。
    let catalog = json!({(crate::multiline::JSON_PAGE):{
        "input":{"required":{"json_text":["STRING"],"layout_override":["STRING"],"seed_override":["INT"]}},
        "output":["STRING"],"output_node":true
    }});
    assert!(
        prompt::compile(&doc, &catalog)
            .unwrap_err()
            .to_string()
            .contains("占位节点")
    );
    let live = restore(&api, &catalog)?;
    assert_eq!(
        prompt::compile(&live, &catalog)?["1"]["inputs"],
        api["1"]["inputs"]
    );
    api["1"]["inputs"]["unknown"] = json!(false);
    let other = restore(&api, &json!({}))?;
    assert!(!crate::multiline::json_page(&other["nodes"][0]));
    assert_eq!(other["nodes"][0]["widgets_values_named"]["unknown"], false);
    Ok(())
}

#[test]
fn legacy_lora_array_is_not_a_wire() -> Result<()> {
    let row =
        json!({"name":"demo","strength":"0.50","clipStrength":1,"active":true,"locked":false});
    let mut source =
        json!({"1":{"class_type":crate::extensions::LOADER,"inputs":{"loras":[row,row]}}});
    let before = source.clone();
    let doc = restore(&source, &json!({}))?;
    assert_eq!(
        doc["nodes"][0]["widgets_values_named"]["loras"],
        json!([row, row])
    );
    assert_eq!(source, before);
    source["1"]["inputs"]["loras"] = json!([row, {}]);
    assert!(restore(&source, &json!({})).is_err());
    source["1"]["inputs"]["loras"] = json!(["missing", 0]);
    assert!(restore(&source, &json!({})).is_err());
    Ok(())
}
