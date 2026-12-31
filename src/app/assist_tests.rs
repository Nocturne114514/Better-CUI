//! 上游插件在隔离后端运行，测试只提交两份仓库合成图。真实工作流的
//! 离线编辑独立验证，不允许复用这些图中的服务名、模型名、图片或提示词。
use super::*;
use crate::multiline::{CAPTION, EXPAND, TAGGER};

const ASSIST: &str = include_str!("../../examples/assistant.json");
const TAGS: &str = include_str!("../../examples/tags.json");

fn execute(doc: &V, catalog: &V) -> Result<BTreeMap<String, String>> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "只允许隔离服务");
    let api = prompt::compile(doc, catalog)?;
    let mut outputs = BTreeMap::new();
    backend::execute(&base, doc, &api, |event| {
        if let Event::Text(id, body) = event {
            outputs.insert(id, body);
        }
    })?;
    Ok(outputs)
}

#[test]
#[ignore = "需要独立的 Prompt Assistant 和 PixAI 服务"]
fn assist_upstream_echo_and_tags() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "只允许隔离服务");
    let m = backend::catalog(&base)?;
    let mut g = parse(ASSIST)?;
    verify_links(&g)?;
    for class in [EXPAND, CAPTION, TAGGER] {
        let node = prompt::create(class, &m[class], [0., 0.]);
        let fields = prompt::names(&node, &m[class]);
        assert_eq!(fields.len(), if class == TAGGER { 16 } else { 8 });
        assert_eq!(
            node["inputs"][0]["name"],
            if class == EXPAND {
                "source_text"
            } else {
                "image"
            }
        );
        if class != TAGGER {
            assert_eq!(prompt::options(prompt::spec(&m[class], "rule")).len(), 2);
            assert!(prompt::next_seeds(&mut json!({"nodes":[node]}), &m));
        }
    }
    for custom in [true, false] {
        g["nodes"][1]["widgets_values"][1] = json!(custom);
        g["nodes"][2]["widgets_values"][1] = json!(custom);
        let got = execute(&g, &m)?;
        let system = if custom {
            "先描述色调，再描述画面中的主要形状。"
        } else {
            "BLUE"
        };
        let desc = |i| format!("图像|{i}|{system}\n\n每帧一句，保留换行。");
        let rule = if custom {
            "把上游描述改写为简洁的分镜提示词。\n保持原有风格，不添加角色。"
        } else {
            "GOLD"
        };
        let expected = format!(
            "写作|1|{rule}|{}\n---\n{}\n\n加入柔和的自然光。",
            desc(0),
            desc(1)
        );
        assert_eq!(got["4"], expected);
        assert_eq!(got["5"], format!("{}\n{}", desc(0), desc(1)));
        println!("assist_custom={custom} frames=2 unload=0,1 merged=match list=match");
    }
    g["nodes"][0]["widgets_values"][2] = json!(1);
    g["nodes"][1]["widgets_values"][4] = json!("示例/描述");
    g["nodes"][2]["widgets_values"][4] = json!("示例/精简");
    g["nodes"][2]["widgets_values"][5] = json!(false);
    let got = execute(&g, &m)?;
    assert!(got["4"].starts_with("精简|0|GOLD|描述|1|BLUE"));
    println!("assist_switch frames=1 choices=match");
    let mut g = parse(TAGS)?;
    verify_links(&g)?;
    for (mode, exclude, threshold, expected) in [
        ("custom", "circle, wide", 0.17, "blue_sky, sample"),
        ("custom", "blue sky", 0.17, "circle, sample"),
        ("custom", "", 0.17, "blue_sky, circle, sample"),
        ("custom", "", 0.92, "sample"),
        ("optimal_calibrated", "", 0.92, "blue_sky, sample"),
    ] {
        let vals = &mut g["nodes"][1]["widgets_values"];
        vals[2] = json!(mode);
        vals[3] = json!(threshold);
        vals[15] = json!(exclude);
        let got = execute(&g, &m)?;
        assert_eq!(got["4"], expected);
        println!("assist_tags={mode} threshold={threshold} output=match");
    }
    Ok(())
}

/// 反向转换用同一方法模拟跨插件版本重开，生成的画布应能被浏览器再次加载。
#[test]
#[ignore = "需要旧版及 V3 标签合并的独立目录"]
fn assist_upstream_tag_migration() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "只允许隔离服务");
    let m = backend::catalog(&base)?;
    let doc = parse(TAGS)?;
    let old = &m["BCUI_LegacyTags"];
    let mut legacy = crate::tag_combiner::repair(&doc, 2, old)?;
    assert_eq!(legacy["nodes"][2]["inputs"][0]["name"], "text_1");
    // 模拟旧版目录，先检查执行图转换再交给实际旧版类执行。
    let mut legacy_meta = m.clone();
    legacy_meta["TagCombiner"] = old.clone();
    let original_api = prompt::compile(&doc, &m)?;
    let converted = prompt::compile(&doc, &legacy_meta)?;
    assert_eq!(converted["3"]["inputs"]["text_1"], json!(["2", 3]));
    assert_eq!(prompt::compile(&legacy, &m)?, original_api);
    let mut restored = crate::tag_combiner::repair(&legacy, 2, &m["TagCombiner"])?;
    assert_eq!(prompt::compile(&restored, &m)?, original_api);
    save(&restored, &PathBuf::from("target/assist-restored.json"))?;
    legacy["nodes"][2]["type"] = json!("BCUI_LegacyTags");
    for flag in [false, true] {
        for g in [&mut legacy, &mut restored] {
            g["nodes"][2]["widgets_values"][0] = json!(flag);
            // 故意包含相同标签，使两个唯一性选项得到不同输出。
            connect(g, (1, 0), (2, 0))?;
        }
        let new = execute(&restored, &m)?;
        let prior = execute(&legacy, &m)?;
        assert_eq!(new, prior);
        assert_eq!(new["4"].contains("sample"), !flag);
    }
    println!("assist_migrate versions=2 flags=2 matched");
    Ok(())
}

#[test]
fn assist_mixed_slots_refuse_ambiguous_or_oversized() -> Result<()> {
    let mut g = parse(TAGS)?;
    let m = crate::controls::editor_meta(&g["nodes"][2], &V::Null).clone();
    g["nodes"][2]["inputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"text_1","type":"STRING","link":null}));
    connect(&mut g, (1, 0), (2, 4))?;
    assert!(crate::tag_combiner::repair(&g, 2, &m).is_err());
    let mut both = json!({"texts.text_0":["7",0],"text_1":["8",0]});
    assert!(crate::tag_combiner::adapt(&mut both, &m).is_err());
    let old = json!({"input":{"required":{"only_unique_diff":["BOOLEAN"]},"optional":{"text_1":["STRING"],"text_2":["STRING"],"text_3":["STRING"],"text_4":["STRING"]}}});
    let mut inputs = json!({"only_unique_diff":false});
    for i in 0..5 {
        inputs[format!("texts.text_{i}")] = json!(["1", i]);
    }
    assert!(crate::tag_combiner::adapt(&mut inputs, &old).is_err());
    // 悬空端口虽没有 link 字段值，也必须重定向，保留路径元数据。
    let mut g = parse(TAGS)?;
    g["floatingLinks"] = json!([{"id":99,"target_id":3,"target_slot":2,"parentId":41}]);
    let mut next = crate::tag_combiner::repair(&g, 2, &old)?;
    assert_eq!(next["floatingLinks"][0]["parentId"], 41);
    assert_eq!(next["nodes"][2]["inputs"][2]["name"], "text_3");
    // 人为在老数组前加一个未连接的槽，让终点下标发生变化。
    next["nodes"][2]["inputs"]
        .as_array_mut()
        .unwrap()
        .swap(2, 3);
    next["floatingLinks"][0]["target_slot"] = json!(3);
    let restored = crate::tag_combiner::repair(&next, 2, &m)?;
    assert_eq!(restored["floatingLinks"][0]["target_slot"], 2);
    Ok(())
}

#[test]
fn assist_local_combiner_repair_and_undo() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let mut count = 0;
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&path)?;
        for g in std::iter::once(&doc).chain(subgraphs(&doc)) {
            for (i, n) in list(&g["nodes"]).iter().enumerate() {
                if n["type"] != "TagCombiner" {
                    continue;
                }
                let meta = crate::controls::editor_meta(n, &V::Null);
                if !crate::tag_combiner::mismatched(n, meta) {
                    continue;
                }
                let mut app = App::new(g.clone(), None, String::new());
                app.catalog = json!({"TagCombiner":meta});
                app.repair_tags(i)?;
                verify_links(&app.doc)?;
                let old_links = list(&n["inputs"])
                    .iter()
                    .filter_map(|p| p["link"].as_i64())
                    .collect::<Vec<_>>();
                let new_links = list(&app.doc["nodes"][i]["inputs"])
                    .iter()
                    .filter_map(|p| p["link"].as_i64())
                    .collect::<Vec<_>>();
                ensure!(old_links == new_links, "标签连接顺序发生变化");
                let saved = app.doc.clone();
                app.history(false);
                ensure!(app.doc == *g, "转换后未能恢复原图");
                app.history(true);
                ensure!(app.doc == saved, "重做未恢复转换结果");
                count += 1;
            }
        }
    }
    println!("assist_local mixed_repaired={count} undo_redo=match submitted=0");
    Ok(())
}
