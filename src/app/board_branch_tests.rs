//! 分支检查必须区分「能直接编译」和「需先确认候选」。常规测试只做本地
//! 编译与指针回放。唯一提交用例限定为本机隔离服务和内置合成图片。
use super::*;

fn sample_branch() -> Result<(Context, App)> {
    let (ctx, mut a) = random_case(false)?;
    for class in ["PreviewImage", "PreviewAny"] {
        a.catalog[class] = json!({"output_node":true,"input":{"required":{}}});
    }
    a.doc["nodes"][1]["title"] = json!("色卡输出");
    let n = &mut a.doc["nodes"][0];
    n["widgets_values"][1] = json!(1);
    n["widgets_values"][3] = json!("increment");
    n["widgets_values"][6] = json!(r"blue sky, tree \(leaf\)");
    n["widgets_values"][8] = json!("copyright,character,general");
    prompt::sync_named(n, &a.catalog[CLASS]);
    // 第二份图库不与任何下游相连。只运行第一份的下游时，不应要求它提供候选。
    let mut other = n.clone();
    other["id"] = json!(777);
    other["pos"] = json!([1300, 0]);
    for op in other["outputs"].as_array_mut().unwrap() {
        op["links"] = V::Null;
    }
    a.doc["nodes"].as_array_mut().unwrap().push(other);
    Ok((ctx, a))
}

#[test]
fn gallery_branch_scope_and_guards() -> Result<()> {
    let (ctx, mut a) = sample_branch()?;
    let targets = vec!["2".to_string(), "3".to_string()];
    let before = a.doc.clone();
    assert!(prompt::compile_outputs(&a.doc, &a.catalog, &targets).is_err());
    assert!(prompt::export_graph(&a.doc, &a.catalog).is_err());
    assert!(prompt::plan_outputs(&a.doc, &a.catalog, &targets, false).is_err());
    let checked = prompt::plan_outputs(&a.doc, &a.catalog, &targets, true)?;
    assert_eq!(checked.nodes, 3);
    assert_eq!(checked.pages, [0]);
    let multiple = prompt::plan_outputs(&a.doc, &a.catalog, &["777".into(), "2".into()], true)?;
    assert_eq!(multiple.pages, [0, 3]);
    a.check_branches()?;
    let mut dialog = a.branch_check.take().unwrap();
    assert_eq!(dialog.ready(), 0);
    assert!(dialog.checked_group(&a).is_err());
    a.branch_check = Some(dialog);
    click(&ctx, &mut a, "#2 · 色卡输出", 410.);
    click(&ctx, &mut a, "核对图库 1 项", 0.);
    assert!(a.board_dialog.is_some() && a.serial == 0 && !a.working());
    let _ = text_control(&ctx, &mut a, "仅运行所选 1 个输出及上游 · #2", 0.);
    click(&ctx, &mut a, "取消运行", 0.);
    assert!(a.board_dialog.is_none() && a.doc == before && a.undo.is_empty());
    // 无关分支配置损坏仍允许选择前一条分支，关联后必须阻止。
    a.doc["nodes"][3]["widgets_values"][1] = json!(0);
    assert_eq!(
        prompt::plan_outputs(&a.doc, &a.catalog, &targets, true)?.pages,
        [0]
    );
    assert!(prompt::plan_outputs(&a.doc, &a.catalog, &["777".into()], true).is_err());
    a.doc["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":88,"type":"PreviewAny","inputs":[]}));
    assert!(!a.offer_board_run(false, &["88".into()])?);
    a.doc = before.clone();
    a.doc["nodes"][0]["inputs"][2]["link"] = json!(999);
    assert!(prompt::plan_outputs(&a.doc, &a.catalog, &targets, true).is_err());
    a.doc = before.clone();
    a.canvas.selected = vec![1, 2];
    a.run_selected()?;
    let _ = text_control(&ctx, &mut a, "仅运行所选 2 个输出及上游", 0.);
    a.doc["nodes"][1]["mode"] = json!(2);
    tick(&ctx, &mut a, vec![]);
    assert!(a.board_dialog.is_none() && a.serial == 0);
    a.doc = before;
    a.reconnect = Some(BASE.into());
    assert!(a.offer_board_run(false, &targets).is_err());
    assert!(a.board_dialog.is_none() && a.serial == 0);
    println!(
        "gallery_branch scope=match shared=one unrelated=skipped order=stable bulk=excluded cancel=clean stale=closed wired=blocked offline=blocked submitted=0"
    );
    Ok(())
}

/// 不向服务器传递任何本机工作流。严格编译结果独立计数，待确认项不能计入可运行数。
#[test]
fn gallery_branch_local_audit() -> Result<()> {
    let (Some(folder), Some(snapshot)) = (
        std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS"),
        std::env::var_os("BETTER_CUI_BRANCH_CATALOG"),
    ) else {
        return Ok(());
    };
    let catalog = crate::compat::read_catalog(&PathBuf::from(snapshot))?;
    let (mut files, mut outputs, mut direct, mut pending, mut affected) = (0, 0, 0, 0, 0);
    let mut resolved = 0;
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&path)?;
        let original = doc.clone();
        files += 1;
        let mut targets = vec![];
        for node in list(&doc["nodes"]) {
            if catalog[text(&node["type"])]["output_node"] != true
                || matches!(node["mode"].as_i64(), Some(2 | 4))
            {
                continue;
            }
            outputs += 1;
            let id = key(&node["id"]);
            let ids = std::slice::from_ref(&id);
            let strict = prompt::compile_outputs(&doc, &catalog, ids);
            let plan = prompt::plan_outputs(&doc, &catalog, ids, true);
            if let Ok(api) = strict {
                let checked = plan?;
                assert!(
                    checked.pages.is_empty() && api.as_object().unwrap().len() == checked.nodes
                );
                direct += 1;
            } else if let Ok(checked) = plan {
                assert!(!checked.pages.is_empty());
                pending += 1;
                targets.push(id);
            }
        }
        if !targets.is_empty() {
            affected += 1;
            let plan = prompt::plan_outputs(&doc, &catalog, &targets, true)?;
            assert!(!plan.pages.is_empty());
            assert!(prompt::compile_outputs(&doc, &catalog, &targets).is_err());
            // 只在执行副本上放入合成文字候选，走与真实确认相同的 Page 和严格编译。
            // 不访问站点，不用预检通过替代实际逐路、组合编译通过。
            let mut snapshot = doc.clone();
            for idx in plan.pages {
                let mut n = crate::board::draw::toggle(&doc, idx, &catalog[CLASS])?;
                let count = n["widgets_values"][1].as_u64().unwrap();
                let selections = (0..count)
                    .map(|i| json!({"prompt":format!("sample-{i}")}))
                    .collect::<Vec<_>>();
                n["widgets_values"][4] = json!(json!({"selections":selections}).to_string());
                prompt::sync_named(&mut n, &catalog[CLASS]);
                crate::board::draw::Page::capture(idx, &n, &doc["links"], &catalog[CLASS])?
                    .apply(&mut snapshot);
            }
            for id in &targets {
                prompt::compile_outputs(&snapshot, &catalog, std::slice::from_ref(id))?;
                resolved += 1;
            }
            let api = prompt::compile_outputs(&snapshot, &catalog, &targets)?;
            assert!(api.as_object().unwrap().len() == plan.nodes);
        }
        assert!(doc == original);
    }
    println!(
        "gallery_branch_local files={files} root_outputs={outputs} direct={direct} awaiting_page={pending} compiled_with_sample={resolved} affected_files={affected} submitted=0"
    );
    Ok(())
}

#[test]
#[ignore = "只在本机隔离图库执行两张合成色卡"]
fn gallery_branch_queue() -> Result<()> {
    ensure!(
        std::env::var("BETTER_CUI_TEST_SERVER").as_deref() == Ok(BASE),
        "需要隔离环境"
    );
    let cat = backend::catalog(BASE)?;
    ensure!(
        cat[CLASS]["python_module"] == "custom_nodes.better_board_fixture",
        "需要固定测试图库"
    );
    let (ctx, mut a) = sample_branch()?;
    let original = a.doc.clone();
    a.repeats = 2;
    a.catalog = V::Null;
    a.enqueue_targets(true, vec!["2".into()]);
    // 首次运行只请求目录，失败回执打开同一目标的选择器，不能换成全图。
    while a.working() {
        let e = a.rx.recv_timeout(Duration::from_secs(20))?;
        if let Event::Run(_, event) = &e {
            assert!(!matches!(event.as_ref(), Event::Queued(_)));
        }
        a.event(&ctx, e);
    }
    assert!(
        a.board_dialog.is_some() && a.doc == original,
        "{}",
        a.status
    );
    // 冷启动尚未经过任何 UI 帧。先让弹窗完成首次布局再查找目标提示。
    for _ in 0..4 {
        tick(&ctx, &mut a, vec![]);
    }
    let _ = text_control(&ctx, &mut a, "仅运行所选 1 个输出及上游 · #2", 0.);
    run_fixture(&ctx, &mut a)?;
    click(&ctx, &mut a, "确认抽取并运行", 0.);
    assert!(
        a.submitting.as_ref().is_some_and(|b| b.front
            && b.pages.len() == 1
            && b.targets == ["2"]
            && b.doc == original)
    );
    let mut ids = vec![];
    let mut colors = BTreeMap::new();
    while a.working() {
        let e = a.rx.recv_timeout(Duration::from_secs(25))?;
        if let Event::Run(seq, event) = &e {
            match event.as_ref() {
                Event::Queued(id) => ids.push(id.clone()),
                Event::Output(id, img, _, _) => {
                    assert_eq!(id, "2");
                    assert_eq!(img.resolution(), [64, 48]);
                    colors.insert(*seq, img.pixels()[0]);
                }
                Event::Text(..) => anyhow::bail!("执行了未选择的文本输出"),
                Event::Error(msg) => anyhow::bail!("{msg}"),
                _ => {}
            }
        }
        a.event(&ctx, e);
    }
    assert_eq!(ids.len(), 2);
    assert_eq!(
        colors.values().copied().collect::<Vec<_>>(),
        [C::from_rgb(75, 150, 100), C::from_rgb(80, 141, 204)]
    );
    let mut expected = original.clone();
    expected["nodes"][0]["widgets_values"][2] = json!(44);
    expected["nodes"][0]["widgets_values_named"]["seed"] = json!(44);
    assert!(a.doc == expected && a.branches.is_empty());
    for id in ids {
        let h = backend::get(&backend::http(), &format!("{BASE}/history/{id}"))?;
        let record = &h[&id];
        assert_eq!(record["prompt"][4], json!(["2"]));
        let api = &record["prompt"][2];
        assert!(
            api.as_object().unwrap().len() == 2
                && api["1"]["class_type"] == CLASS
                && api["2"]["class_type"] == "PreviewImage"
        );
        assert!(record["outputs"]["2"].is_object() && record["outputs"].get("3").is_none());
    }
    println!(
        "gallery_branch_queue cold=offered targets=2 api=1,2 histories=2 extra_outputs=0 rgb=match next=44 unrelated_seed=42 submitted=2"
    );
    Ok(())
}
