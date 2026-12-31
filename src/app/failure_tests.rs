//! 错误定位同时覆盖后端协议与前端执行路径。涉及真实服务的测试只提交
//! 合成图；本机工作流只编译、定位和核对字节，不传给服务。
use super::*;
use crate::issues::Issue;
use egui::Context;

fn example() -> Result<V> {
    parse(include_str!("../../examples/instances.json"))
}

fn runtime(path: &str) -> Issue {
    Issue::runtime(
        &json!({"node_id":path,"node_type":"ImageInvert","exception_type":"ValueError","exception_message":"bad image","current_inputs":{"image":"secret"},"traceback":["private"]}),
    )
}

#[test]
fn failure_parser_limits_and_missing_types() {
    let top = json!({"error":{"message":"missing","extra_info":{"node_id":12,"class_type":"X"}},"node_errors":{}});
    let items = Issue::response(&top);
    assert_eq!((&*items[0].path, &*items[0].class), ("12", "X"));
    let entry = json!({"message":"校".repeat(2000),"extra_info":{"input_name":"width","received_value":"unused"}});
    let response =
        json!({"node_errors":{"11:7":{"class_type":"ImageInvert","errors":vec![entry;200]}}});
    let items = Issue::response(&response);
    assert_eq!(items.len(), crate::issues::LIMIT + 1);
    assert_eq!(items[0].message.chars().count(), 769);
    assert_eq!(items[0].input, "width");
    assert_eq!(runtime("11:7").message, "ValueError · bad image");
    assert!(Issue::response(&json!({"error":{"type":"prompt_no_outputs"}})).is_empty());
}

#[test]
fn failure_tabs_stale_and_selection() -> Result<()> {
    let ctx = Context::default();
    let doc = example()?;
    let mut app = App::new(doc.clone(), None, String::new());
    for seq in 1..=2 {
        app.runs.insert(seq, "queued".into());
        app.tabs.bind(seq);
        app.begin_check(seq);
    }
    app.add_document(doc.clone(), None);
    app.run_event(&ctx, 2, Event::Issues(vec![runtime("11:7")]));
    app.run_event(&ctx, 1, Event::Issues(vec![runtime("10:7")]));
    assert!(app.problems.entries.is_empty());
    app.activate(0)?;
    assert_eq!(app.problems.entries.len(), 1);
    assert_eq!(app.problems.entries[0].path, "11:7");
    app.jump_issue(&ctx, 0)?;
    assert_eq!(app.canvas.prefix.as_deref(), Some("11:"));
    assert!(app.inspector && app.undo.is_empty() && app.doc == doc);
    app.back();
    app.navigate(Some(0));
    let mut layout = crate::canvas::Geometry::new(app.g(), &app.catalog, subgraphs(&app.doc));
    app.problems.mark(&app.doc, &app.canvas, &mut layout);
    assert!(layout.failures.is_empty());
    app.navigate(None);
    // 保留相同编号，模拟等待回执期间将内部节点替换为另一种类型。
    app.checkpoint();
    graph_mut(&mut app.doc, Some(0))["nodes"][1]["type"] = json!("Replacement");
    assert!(app.jump_issue(&ctx, 0).is_err());
    assert!(app.sub.is_none() && app.parents.is_empty());
    app.history(false);
    app.jump_issue(&ctx, 0)?;
    assert_eq!(app.canvas.prefix.as_deref(), Some("11:"));
    app.begin_check(3);
    assert!(app.problems.entries.is_empty() && app.geometry.is_none());
    Ok(())
}

#[test]
fn failure_compile_missing_field_is_structured() -> Result<()> {
    let mut doc = empty_workflow();
    doc["nodes"] = json!([{"id":44,"type":"PreviewImage","inputs":[],"widgets_values":[]}]);
    let cat =
        json!({"PreviewImage":{"output_node":true,"input":{"required":{"images":["IMAGE"]}}}});
    for error in [
        prompt::compile(&doc, &cat),
        prompt::compile_outputs(&doc, &cat, &["44".into()]),
    ] {
        let e = error.unwrap_err();
        let issue = e.downcast_ref::<Issue>().context("缺少定位信息")?;
        assert_eq!(
            (&*issue.path, &*issue.class, &*issue.input),
            ("44", "PreviewImage", "images")
        );
        assert_eq!(e.to_string(), "#44 PreviewImage 缺少输入 images");
    }
    Ok(())
}

#[test]
fn failure_api_history_remaps_runtime_and_unknown() -> Result<()> {
    let n = json!({"class_type":"ImageInvert","inputs":{}});
    let api = json!({"2_6":n,"2:6":n,"2_6_":n});
    let mut entry = json!({"outputs":{"2:6":{"text":["ok"]}},"status":{"messages":[
        ["execution_error",{"node_id":"2:6","node_type":"ImageInvert","exception_message":"bad image"}],
        ["execution_error",{"node_id":"2_6__","node_type":"ImageInvert"}]
    ]}});
    let doc = crate::api_import::restore_history(&api, &json!({}), &mut entry)?;
    let error = Issue::runtime(&entry["status"]["messages"][0][1]);
    assert_eq!(error.path, "2_6__");
    assert_eq!(entry["outputs"][&error.path]["text"][0], "ok");
    let (_, idx) = issue_target(&doc, &error)?;
    assert_eq!(doc["nodes"][idx]["id"], error.path);
    let unknown = Issue::runtime(&entry["status"]["messages"][1][1]);
    assert!(issue_target(&doc, &unknown).is_err());
    Ok(())
}

fn isolated() -> Result<String> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "只允许隔离服务");
    Ok(base)
}

#[test]
#[ignore = "使用本地节点目录，只读编译"]
fn failure_local_workflows() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let cat = backend::catalog(&isolated()?)?;
    let ctx = Context::default();
    let (mut count, mut valid, mut found, mut no_output) = (0, 0, 0, 0);
    for file in std::fs::read_dir(dir)? {
        let p = file?.path();
        if !p
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        count += 1;
        let doc = load(&p)?;
        match prompt::compile(&doc, &cat) {
            Ok(_) => valid += 1,
            Err(e) if e.is::<prompt::NoOutput>() => no_output += 1,
            Err(e) => {
                let Some(issue) = e.downcast_ref::<Issue>() else {
                    continue;
                };
                let mut app = App::new(doc.clone(), None, String::new());
                app.receive_issues(0, vec![issue.clone()]);
                app.jump_issue(&ctx, 0)?;
                let i = app.canvas.selected[0];
                assert_eq!(
                    app.canvas.output_key(&app.g()["nodes"][i]).as_ref(),
                    Some(&issue.path)
                );
                assert!(app.undo.is_empty() && !app.working() && doc == load(&p)?);
                found += 1;
            }
        }
    }
    println!(
        "failure_local files={count} full={valid} located={found} no_output={no_output} submitted=0"
    );
    Ok(())
}

#[test]
#[ignore = "隔离服务只运行无模型的双实例图"]
fn failure_validation_upstream() -> Result<()> {
    for (bad, accepted) in [(1, true), (0, false)] {
        let mut doc = example()?;
        doc["nodes"][bad]["widgets_values"][0] = json!(0);
        let mut app = App::new(doc.clone(), None, isolated()?);
        let mut cpu = crate::native::Cpu::new();
        let ctx = cpu.ctx.clone();
        app.submit(doc.clone(), 1, true, false, vec![]);
        let mut queued = 0;
        while app.working() {
            let e = app.rx.recv_timeout(Duration::from_secs(30))?;
            if let Event::Run(_, event) = &e {
                if matches!(event.as_ref(), Event::Queued(_)) {
                    queued += 1;
                }
                if let Event::Error(msg) = event.as_ref() {
                    ensure!(!accepted, "{msg}");
                }
            }
            app.event(&ctx, e);
        }
        assert_eq!(queued, usize::from(accepted));
        assert_eq!(app.problems.entries.len(), 1, "{}", app.status);
        let issue = &app.problems.entries[0];
        assert_eq!(
            (&*issue.path, &*issue.input, issue.stage),
            (if accepted { "2" } else { "1" }, "width", "校验")
        );
        assert!(issue.message.contains(if accepted {
            "受影响的输出 2 个"
        } else {
            "受影响的输出 4 个"
        }));
        assert_eq!(app.gallery.nodes.contains_key("11:6"), accepted);
        assert!(!app.gallery.nodes.contains_key("10:6"));
        if accepted {
            assert!(app.status.starts_with("部分完成"));
            // 只借用指针轨迹。画布、目录、错误和预览都来自本次真实的隔离服务交互。
            app.relink_probe = App::failure_example()?.relink_probe;
            cpu.menu_snapshot(&mut app, "target/failure-partial.png")?;
            app.relink_probe = None;
        }
        app.jump_issue(&ctx, 0)?;
        assert_eq!(app.canvas.selected, [bad]);
        assert!(app.doc == doc && app.undo.is_empty());
        println!(
            "failure_validation accepted={accepted} queued={queued} input=width valid_preview={accepted}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "仅启用隔离 H3 声明时测试，执行方法固定抛出 RuntimeError"]
fn failure_h3_upstream_runtime() -> Result<()> {
    let base = isolated()?;
    let cat = backend::catalog(&base)?;
    ensure!(
        cat["ReservedVRAMSetter"]["python_module"] == "custom_nodes.better_h3_fixture",
        "仅使用禁止运行的测试替身"
    );
    let prompt = json!({"41":{"class_type":"ReservedVRAMSetter","inputs":{"reserved":0.6,"mode":"manual","seed":1,"auto_max_reserved":0.0,"clean_gpu_before":false}}});
    let mut id = String::new();
    let mut events = vec![];
    let res = backend::execute(&base, &empty_workflow(), &prompt, |e| match e {
        Event::Queued(job) => id = job,
        Event::Issues(items) => events.extend(items),
        _ => {}
    });
    assert!(res.is_err() && !id.is_empty());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].path, "41");
    assert!(events[0].message.contains("H3 control comparison only"));
    // WebSocket 可在服务持久化结果之前送达。只轮询历史，不能重发 POST。
    let http = backend::http();
    let mut history = V::Null;
    for _ in 0..40 {
        history = backend::get(&http, &format!("{base}/history/{id}"))?;
        if !history[&id].is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut backup = vec![];
    assert!(
        backend::results(&http, &base, &history[&id], Default::default(), &mut |e| {
            if let Event::Issues(items) = e {
                backup.extend(items)
            }
        })
        .is_err()
    );
    assert_eq!(backup.len(), 1);
    assert_eq!(backup[0].message, events[0].message);
    assert_eq!(backup[0].path, events[0].path);
    println!("failure_runtime node=41 history=match posted=1");
    Ok(())
}
