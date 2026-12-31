//! 使用真实打包器保留边界连线。所有模型和文本均为隔离测试夹具，用户图只读检查另行运行。
use super::tests::{drain_requests, gesture, text_control, tick};
use super::*;
use crate::{models::triggers, subgraph::pack};
use egui::Context;

fn fixture() -> Result<V> {
    let mut doc = parse(include_str!("../../scripts/compat/adapters.json"))?;
    connect(&mut doc, (1, 2), (5, 3))?;
    Ok(doc)
}

fn index(doc: &V, sub: Option<usize>, ty: &str) -> usize {
    list(&graph(doc, sub)["nodes"])
        .iter()
        .position(|n| n["type"] == ty)
        .unwrap()
}

/// 同一份定义只有一份可持久化的词组。缺少接线、列表不同均须在发出 GET 之前拒绝。
#[test]
fn nested_triggers_shared_and_disconnected() -> Result<()> {
    let (mut doc, host) = pack(&fixture()?, None, &[5], &Default::default())?;
    let mut copy = doc["nodes"][host[0]].clone();
    copy["inputs"][0]["link"] = V::Null;
    copy["outputs"][0]["links"] = json!([]);
    let second = insert(&mut doc, copy)?;
    let plan = |doc: &V| triggers::plan(doc, &V::Null, None, 1);
    assert!(plan(&doc).err().unwrap().to_string().contains("未连接"));
    connect(&mut doc, (1, 2), (second, 0))?;
    plan(&doc)?;
    let mut duplicate = doc["nodes"][1].clone();
    duplicate["inputs"][0]["link"] = V::Null;
    for p in duplicate["outputs"].as_array_mut().unwrap() {
        p["links"] = json!([]);
    }
    let source = insert(&mut doc, duplicate)?;
    connect(&mut doc, (source, 2), (second, 0))?;
    plan(&doc)?;
    doc["nodes"][source]["widgets_values"][2][0]["name"] = json!("other");
    assert!(plan(&doc).err().unwrap().to_string().contains("不同 LoRA"));
    assert!(triggers::plan(&doc, &V::Null, Some(0), 0).is_err());
    doc["nodes"][second]["mode"] = json!(2);
    plan(&doc)?;
    Ok(())
}

/// 源和目标在并列子图，加载器还多包一层。对照编译器寻址，验证真实 HTTP、撤销与提交。
#[test]
#[ignore = "需要隔离服务的合成 LoRA 和触发词索引"]
fn compat_upstream_fixture_nested_triggers() -> Result<()> {
    let base = std::env::var("BETTER_CUI_COMPAT_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅运行隔离服务");
    let (doc, loader) = pack(&fixture()?, None, &[1], &Default::default())?;
    let (doc, _) = pack(&doc, None, &loader, &Default::default())?;
    let toggle = index(&doc, None, extensions::TRIGGER);
    let (doc, toggle_host) = pack(&doc, None, &[toggle], &Default::default())?;
    let mut a = App::new(doc, None, base.clone());
    let ctx = Context::default();
    a.event(&ctx, Event::Catalog(backend::catalog(&base)?));
    let toggle_sub = Some(2);
    let original = a.doc.clone();
    let compiled = prompt::compile(&a.doc, &a.catalog)?;
    let from = compiled
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, v)| v["class_type"] == extensions::LOADER)
        .unwrap()
        .0;
    let to = compiled
        .as_object()
        .unwrap()
        .values()
        .find(|v| v["class_type"] == extensions::TRIGGER)
        .unwrap();
    assert_eq!(to["inputs"]["trigger_words"], json!([from, 2]));
    a.action(Action::Open(toggle_host[0]))?;
    assert_eq!(a.sub, toggle_sub);
    // 模拟查询途中仅修改兄弟图，原先只比较当前图会错过这类修改。
    a.sync_triggers(0);
    graph_mut(&mut a.doc, Some(0))["nodes"][0]["title"] = json!("Changed while waiting");
    drain_requests(&ctx, &mut a);
    assert!(a.status.contains("过期"), "{}", a.status);
    assert_eq!(
        graph(&a.doc, Some(0))["nodes"][0]["title"],
        "Changed while waiting"
    );
    a.doc = original.clone();
    a.canvas.selected = vec![0];
    a.inspector = true;
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let button = text_control(&ctx, &mut a, "同步触发词", 900.);
    gesture(&ctx, &mut a, button, button);
    drain_requests(&ctx, &mut a);
    assert_eq!(a.status, "触发词已同步");
    let words = &a.g()["nodes"][0]["widgets_values"];
    assert_eq!(words[4], "calibration");
    assert_eq!(words[3][0]["strength"], 1.25);
    let synced = a.doc.clone();
    a.history(false);
    assert_eq!(a.doc, original);
    a.history(true);
    assert_eq!(a.doc, synced);
    a.navigate(Some(0));
    a.auto_triggers = true;
    a.action(Action::ToggleLora(0, 0))?;
    tick(&ctx, &mut a, vec![]);
    drain_requests(&ctx, &mut a);
    assert_eq!(
        graph(&a.doc, toggle_sub)["nodes"][0]["widgets_values"][4],
        ""
    );
    a.history(false);
    assert_eq!(a.doc, synced);
    a.navigate(None);
    // 对照脚本按需取得固定的合成工作流，拒绝覆盖旧结果。用户文档不参与此路径。
    if std::env::var_os("BETTER_CUI_TRIGGER_EXPORT").is_some() {
        write_new_json(std::path::Path::new("target/xlora-nested.json"), &a.doc)?;
        let mut cpu = crate::native::Cpu::new();
        let mut view = App::new(a.doc.clone(), None, base.clone());
        view.open_models(&cpu.ctx, true, false)?;
        // 模拟某个加载器还支持一个通用模型目录没有列出的同短名文件。
        let spec = &mut view.catalog["LoraLoader"]["input"]["required"]["lora_name"];
        let paths = if spec[0].is_array() {
            &mut spec[0]
        } else {
            &mut spec[1]["options"]
        };
        paths
            .as_array_mut()
            .context("缺少 LoRA 路径")?
            .push(json!("A/蓝色 #2.pt"));
        view.models.loader = 2;
        view.navigate(Some(0));
        view.canvas.selected = vec![0];
        view.inspector = true;
        let shot = std::path::Path::new("target/xlora-view.png");
        ensure!(!shot.exists(), "请移走上次截图");
        cpu.snapshot(&mut view, Some(shot))?;
    }
    a.start(true);
    drain_requests(&ctx, &mut a);
    assert!(a.status.starts_with("完成"), "{}", a.status);
    assert_eq!(a.gallery.text["7"], "(calibration:1.25)");
    assert_eq!(a.gallery.text["4"], "1.7500");
    println!(
        "nested_triggers source={from}:2 stale=discarded click=match manual_undo=match auto_undo=match output={} model={}",
        a.gallery.text["7"], a.gallery.text["4"]
    );
    Ok(())
}

#[test]
fn nested_triggers_reject_runtime_overrides() -> Result<()> {
    let (mut doc, _) = pack(&fixture()?, None, &[1], &Default::default())?;
    let toggle = index(&doc, None, extensions::TRIGGER);
    triggers::plan(&doc, &V::Null, None, toggle)?;
    let original = doc.clone();
    for slot in [1, 2, 4] {
        doc = original.clone();
        graph_mut(&mut doc, Some(0))["nodes"][0]["inputs"][slot]["link"] = json!(999);
        assert!(triggers::plan(&doc, &V::Null, None, toggle).is_err());
    }
    Ok(())
}

fn stack_doc() -> Result<V> {
    parse(include_str!("../../examples/lora-stack.json"))
}

/// 第 1 路和第 3 路共用一个输出，删中间一路不能破坏重复引用或末端空槽。
#[test]
fn lora_stack_links_and_undo() -> Result<()> {
    let mut a = App::new(stack_doc()?, None, String::new());
    let before = a.doc.clone();
    let detach = a.doc["nodes"][9]["inputs"][1]["link"].clone();
    a.action(Action::Detach(detach))?;
    let ports = list(&a.doc["nodes"][9]["inputs"]);
    assert_eq!(ports.len(), 3);
    assert_eq!(ports[1]["name"], "lora_stack2");
    assert_eq!(ports[1]["link"], before["nodes"][9]["inputs"][2]["link"]);
    assert_eq!(
        slot(
            list(&a.doc["links"])
                .iter()
                .find(|e| slot(e, 0) == &ports[1]["link"])
                .unwrap(),
            4
        ),
        1
    );
    a.action(Action::Connect((Some(8), 0), (Some(9), 2)))?;
    assert_eq!(a.doc["nodes"][9]["inputs"][3]["name"], "lora_stack4");
    a.history(false);
    a.history(false);
    assert_eq!(a.doc, before);
    // 确实断开时保留最少两个输入。接到第二路时，第一路本就存在的空洞不能删。
    for id in [9, 8, 7] {
        a.action(Action::Detach(json!(id)))?;
    }
    assert_eq!(list(&a.doc["nodes"][9]["inputs"]).len(), 2);
    a.action(Action::Connect((Some(7), 0), (Some(9), 1)))?;
    assert_eq!(list(&a.doc["nodes"][9]["inputs"]).len(), 3);
    assert!(a.doc["nodes"][9]["inputs"][0]["link"].is_null());
    Ok(())
}

#[test]
fn lora_stack_shared_loader_and_cycles() -> Result<()> {
    let mut doc = stack_doc()?;
    for i in [1, 5, 7, 8, 9] {
        triggers::plan(&doc, &V::Null, None, i)?;
    }
    // 循环边、未知生产者均不能把已有词组误清空。
    connect(&mut doc, (9, 0), (7, 2))?;
    assert!(
        triggers::plan(&doc, &V::Null, None, 5)
            .err()
            .unwrap()
            .to_string()
            .contains("循环")
    );
    let mut doc = stack_doc()?;
    doc["nodes"][7]["type"] = json!("RuntimeStack");
    assert!(triggers::plan(&doc, &V::Null, None, 5).is_err());
    // 同一内部加载器和开关被实例化两次，只有父级的栈输入不同。
    let (mut doc, host) = pack(&stack_doc()?, None, &[1, 5], &Default::default())?;
    let mut copy = doc["nodes"][host[0]].clone();
    for p in copy["inputs"].as_array_mut().unwrap() {
        p["link"] = V::Null;
    }
    for p in copy["outputs"].as_array_mut().unwrap() {
        p["links"] = json!([]);
    }
    let second = insert(&mut doc, copy)?;
    let k = list(&doc["nodes"][second]["inputs"])
        .iter()
        .position(|p| p["type"] == "LORA_STACK")
        .unwrap();
    let mixer = index(&doc, None, extensions::COMBINER);
    connect(&mut doc, (mixer, 0), (second, k))?;
    triggers::plan(&doc, &V::Null, None, mixer)?;
    let stack = index(&doc, None, extensions::STACKER);
    connect(&mut doc, (stack, 0), (second, k))?;
    assert!(
        triggers::plan(&doc, &V::Null, None, mixer)
            .err()
            .unwrap()
            .to_string()
            .contains("不同 LoRA")
    );
    Ok(())
}

/// 用实际上游 Stacker、合并器与 Loader 执行秩一补丁，核对重复权重和词组。
#[test]
#[ignore = "需要已准备 LoRA 栈的隔离服务"]
fn compat_upstream_fixture_lora_stack() -> Result<()> {
    let base = std::env::var("BETTER_CUI_COMPAT_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅运行隔离服务");
    let ctx = Context::default();
    let mut a = App::new(stack_doc()?, None, base.clone());
    a.event(&ctx, Event::Catalog(backend::catalog(&base)?));
    let fresh = prompt::create(
        extensions::STACKER,
        &a.catalog[extensions::STACKER],
        [0., 0.],
    );
    assert_eq!(list(&fresh["inputs"]).len(), 3);
    assert_eq!(fresh["inputs"][2]["name"], "lora_stack");
    assert_eq!(models::target(&fresh), Some((0, 3)));
    let expected = a.doc["nodes"][5]["widgets_values"].clone();
    a.doc["nodes"][5]["widgets_values"][3] =
        json!([{"text":"calibration","strength":1.25,"active":true}]);
    a.doc["nodes"][5]["widgets_values"][4] = json!("calibration");
    a.sync_triggers(7);
    drain_requests(&ctx, &mut a);
    assert_eq!(a.status, "触发词已同步");
    assert_eq!(a.doc["nodes"][5]["widgets_values"], expected);
    let original = a.doc.clone();
    a.auto_triggers = true;
    a.action(Action::ToggleLora(7, 0))?;
    tick(&ctx, &mut a, vec![]);
    drain_requests(&ctx, &mut a);
    assert_eq!(a.doc["nodes"][5]["widgets_values"][4], "warm,, calibration");
    a.history(false);
    assert_eq!(a.doc, original);
    a.start(true);
    drain_requests(&ctx, &mut a);
    assert!(a.status.starts_with("完成"), "{}", a.status);
    assert_eq!(a.gallery.text["4"], "8.7500");
    println!(
        "lora_stack model={} words={} loaded={}",
        a.gallery.text["4"], a.gallery.text["7"], a.gallery.text["5"]
    );
    assert_eq!(
        a.gallery.text["7"],
        "blue, sky, mist, warm, blue, sky, mist, (calibration:1.25)"
    );
    // 用真实后端目录恢复 API，并再次导出。权重字符串、数组包装和重复的边都要相同。
    let api = prompt::compile(&a.doc, &a.catalog)?;
    for fields in [
        api["10"]["inputs"].clone(),
        json!({"lora_stack10":["8",0],"lora_stack2":["9",0]}),
        json!({"lora_stack_b":["8",0],"lora_stack_a":["9",0]}),
    ] {
        let mut variant = api.clone();
        variant["10"]["inputs"] = fields;
        let restored = crate::api_import::restore(&variant, &a.catalog)?;
        let back = prompt::compile(&restored, &a.catalog)?;
        for id in ["2", "6", "8", "9", "10"] {
            assert_eq!(back[id]["inputs"], variant[id]["inputs"], "#{id}");
        }
        if variant != api {
            let plan = triggers::plan(
                &restored,
                &a.catalog,
                None,
                index(&restored, None, extensions::COMBINER),
            )?;
            let result = triggers::sync(&base, &restored, plan)?;
            assert_eq!(
                result["nodes"][5]["widgets_values"][4],
                "warm,, blue, sky,, mist,, calibration"
            );
        }
    }
    // 只提交随仓库附带的合成加载器。确认第二次执行使用新参数而非缓存结果。
    a.action(Action::LoraWeight(1, 0, extensions::Weight::Model(0.05)))?;
    a.start(true);
    drain_requests(&ctx, &mut a);
    assert!(a.status.starts_with("完成"), "{}", a.status);
    assert_eq!(a.gallery.text["4"], "8.8000");
    println!("lora_weight_after_edit={}", a.gallery.text["4"]);
    a.history(false);
    let (wrapped, _) = pack(&a.doc, None, &[1, 5], &Default::default())?;
    let mixer = index(&wrapped, None, extensions::COMBINER);
    let plan = triggers::plan(&wrapped, &a.catalog, None, mixer)?;
    let synced = triggers::sync(&base, &wrapped, plan)?;
    let k = index(&synced, Some(0), extensions::TRIGGER);
    assert_eq!(
        graph(&synced, Some(0))["nodes"][k]["widgets_values"],
        expected
    );
    Ok(())
}

/// 同一组动作交给 scripts/compat/lora_stack.py 的上游 JS。只输出端口和源节点号，
/// 便于对照退出重开后的执行图，避免测试依赖本地 LoRA 数据或浏览器的坐标。
#[test]
fn lora_stack_port_sequence() -> Result<()> {
    let mut a = App::new(stack_doc()?, None, String::new());
    let mut catalog = json!({});
    for n in list(&a.doc["nodes"]) {
        catalog[text(&n["type"])] = json!({});
    }
    let snapshot = |a: &App, label: &str| -> Result<V> {
        let api = prompt::export_graph(&a.doc, &catalog)?;
        let ports = list(&a.doc["nodes"][9]["inputs"]);
        let links = &api["10"]["inputs"];
        let names: Vec<_> = ports.iter().map(|p| &p["name"]).collect();
        assert_eq!(ports.len(), (links.as_object().unwrap().len() + 1).max(2));
        Ok(json!({"label":label,"names":names,"links":links}))
    };
    for i in (0..3).rev() {
        a.action(Action::Detach(
            a.doc["nodes"][9]["inputs"][i]["link"].clone(),
        ))?;
    }
    let mut states = vec![snapshot(&a, "empty")?];
    for (i, src) in [7, 8, 7].into_iter().enumerate() {
        a.action(Action::Connect((Some(src), 0), (Some(9), i)))?;
    }
    states.push(snapshot(&a, "repeat")?);
    a.action(Action::Detach(
        a.doc["nodes"][9]["inputs"][1]["link"].clone(),
    ))?;
    states.push(snapshot(&a, "detach")?);
    a.action(Action::Connect((Some(8), 0), (Some(9), 2)))?;
    states.push(snapshot(&a, "rejoin")?);
    for i in 3..10 {
        a.action(Action::Connect((Some(7 + i % 2), 0), (Some(9), i)))?;
    }
    states.push(snapshot(&a, "ten")?);
    let reopened = App::new(parse(&serde_json::to_string(&a.doc)?)?, None, String::new());
    states.push(snapshot(&reopened, "reopen")?);
    assert_eq!(states[5]["links"], states[4]["links"]);
    println!("combiner_cases={}", V::Array(states));
    Ok(())
}

/// 将相同的布尔操作交给原版控件。包含关闭的组内成员、同名词、带括号的逗号、
/// 单成员组、旧权重与重新启用。按钮的一步撤销必须还原包括子项在内的全部状态。
#[test]
fn lora_stack_toggle_sequence() -> Result<()> {
    let mut doc = stack_doc()?;
    let v = &mut doc["nodes"][5]["widgets_values"];
    v[3][0]["items"][1]["active"] = json!(false);
    v[3][3]["active"] = json!(false);
    v[3][4]["strength"] = json!(0.85);
    v[4] =
        json!("blue, sky,, mist,, warm,, blue, sky,, mist,, calibration,,, (one,two:1.20), amber");
    let initial = v.clone();
    let mut a = App::new(doc, None, String::new());
    let mut cases = Vec::new();
    let clicks = [1, 1, 0, 0, 2, 2];
    for slot in clicks {
        let old = a.doc.clone();
        a.action(Action::Widget(5, slot, egui::Pos2::ZERO))?;
        let values = &a.doc["nodes"][5]["widgets_values"];
        assert_ne!(values[slot], old["nodes"][5]["widgets_values"][slot]);
        let api = extensions::serialize(
            extensions::TRIGGER,
            "toggle_trigger_words",
            values[3].clone(),
        );
        cases.push(json!({"values":values,"api":api["__value__"]}));
        a.history(false);
        assert_eq!(a.doc, old);
        a.history(true);
    }
    assert_eq!(cases[0]["values"][3][0]["items"][1]["active"], false);
    assert_eq!(cases[2]["values"][3][8]["text"], "(one,two:1.20)");
    assert!(cases[5]["values"][3][5]["strength"].is_null());
    println!(
        "trigger_cases={}",
        json!({"initial":initial,"clicks":clicks,"cases":cases})
    );
    Ok(())
}

fn wheel(dy: f32) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0., dy),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    }
}
fn chip(a: &App, row: usize) -> (egui::Rect, Option<egui::Rect>) {
    let (_, _, r, edit) = a
        .canvas
        .triggers
        .targets
        .iter()
        .find(|(i, j, ..)| *i == 5 && *j == row)
        .unwrap();
    (*r, *edit)
}

fn trigger_window(ctx: &Context) -> Result<App> {
    let mut a = App::new(stack_doc()?, None, String::new());
    a.canvas.triggers.probe = Some([None; 3]);
    a.canvas.focus_node = Some(5);
    for _ in 0..3 {
        tick(ctx, &mut a, vec![]);
    }
    Ok(a)
}

/// 使用真实的原始事件。一次滚轮后立刻移开，平滑余量不得再次缩放画布或修改下一个词。
#[test]
fn trigger_wheel_pointer_roundtrip() -> Result<()> {
    let ctx = Context::default();
    let mut a = trigger_window(&ctx)?;
    let z = a.canvas.zoom;
    let original = a.doc.clone();
    let pos = chip(&a, 0).0.center();
    let blank = egui::pos2(840., 90.);
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::PointerMoved(pos), wheel(1.)],
    );
    assert_eq!(a.doc["nodes"][5]["widgets_values"][3][0]["strength"], 1.02);
    tick(&ctx, &mut a, vec![egui::Event::PointerMoved(blank)]);
    for _ in 0..36 {
        tick(&ctx, &mut a, vec![]);
    }
    assert_eq!(a.canvas.zoom, z);
    assert_eq!(chip(&a, 0).0.center(), pos);
    a.history(false);
    assert_eq!(a.doc, original);
    a.history(true);
    assert_eq!(a.doc["nodes"][5]["widgets_values"][3][0]["strength"], 1.02);
    tick(&ctx, &mut a, vec![wheel(1.)]);
    for _ in 0..45 {
        tick(&ctx, &mut a, vec![]);
    }
    assert!((a.canvas.zoom / z - 1.1).abs() < 0.002);
    Ok(())
}

/// 模拟原版 JS 的分组和单词两种 DOM 控件。对照脚本读取每次操作后的完整
/// 标签数组和执行参数，包含强度归零、重复项、独立成员及不同方向的连续滚轮。
#[test]
fn trigger_wheel_sequence() -> Result<()> {
    let ctx = Context::default();
    let mut a = trigger_window(&ctx)?;
    let v = &mut a.doc["nodes"][5]["widgets_values"];
    v[3][1].as_object_mut().unwrap().remove("items");
    v[3][1]["strength"] = json!(0.01);
    let initial = v[3].clone();
    let mut states = Vec::new();
    let record = |a: &App| {
        let raw = &a.doc["nodes"][5]["widgets_values"][3];
        let api = extensions::serialize(extensions::TRIGGER, "toggle_trigger_words", raw.clone());
        json!({"tags":raw,"api":api["__value__"]})
    };
    tick(&ctx, &mut a, vec![]);
    for (row, dy) in [(0, 1.), (0, 1.), (1, -1.), (1, -1.), (1, 1.), (5, -1.)] {
        let pos = chip(&a, row).0.center();
        tick(
            &ctx,
            &mut a,
            vec![egui::Event::PointerMoved(pos), wheel(dy)],
        );
        states.push(record(&a));
    }
    assert_eq!(states[0]["tags"][0]["strength"], 1.02);
    assert_eq!(states[3]["tags"][1]["strength"], 0.);
    assert_eq!(states[5]["tags"][5]["strength"], 1.23);
    let edit = chip(&a, 0).1.unwrap().center();
    gesture(&ctx, &mut a, edit, edit);
    assert!(a.canvas.triggers.is_open());
    let before = a.doc.clone();
    tick(&ctx, &mut a, vec![]);
    let child = a.canvas.triggers.probe.unwrap()[2].unwrap();
    gesture(&ctx, &mut a, child, child);
    assert_eq!(
        a.doc["nodes"][5]["widgets_values"][3][0]["items"][1]["active"],
        false
    );
    assert_eq!(a.doc["nodes"][5]["widgets_values"][3][0]["active"], true);
    states.push(record(&a));
    a.history(false);
    assert_eq!(a.doc, before);
    println!(
        "trigger_wheel_cases={}",
        json!({"initial":initial,"states":states})
    );
    Ok(())
}

#[test]
fn trigger_wheel_front_and_disabled() -> Result<()> {
    let ctx = Context::default();
    let mut a = trigger_window(&ctx)?;
    let pos = chip(&a, 0).0.center();
    let world = a.canvas.world(pos);
    let note = crate::notes::create("Note", [world.x - 60., world.y]);
    insert(&mut a.doc, note)?;
    a.invalidate();
    let before = a.doc.clone();
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::PointerMoved(pos), wheel(1.)],
    );
    assert_eq!(a.doc, before);
    let mut a = trigger_window(&ctx)?;
    a.doc["nodes"][5]["widgets_values"][2] = json!(false);
    let original = a.doc.clone();
    let z = a.canvas.zoom;
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::PointerMoved(pos), wheel(1.)],
    );
    assert_eq!(a.doc, original);
    assert!(a.canvas.zoom > z);
    Ok(())
}

/// 从工作流世界坐标点击实际箭头。点击折叠时覆盖独立 CLIP，每次点击仅产生一次撤销。
#[test]
fn lora_weight_pointer_sequence() -> Result<()> {
    let ctx = Context::default();
    let mut a = App::new(stack_doc()?, None, String::new());
    a.canvas.focus_node = Some(1);
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let original = a.doc.clone();
    let initial = original["nodes"][1]["widgets_values"][2].clone();
    let mut states = vec![];
    // 示例 #2 第一行，右侧依次测模型加、CLIP 减、收起、联动加、展开、模型减、CLIP 加。
    for (offset, m, c) in [
        (96.5, "0.80", "0.50"),
        (75.5, "0.80", "0.45"),
        (183., "0.80", "0.80"),
        (12.5, "0.85", "0.85"),
        (99., "0.85", "0.85"),
        (159.5, "0.80", "0.85"),
        (12.5, "0.80", "0.90"),
    ] {
        // LiteGraph 的 pos 是正文起点，标题栏在其上方。由实际边界计算第一行中心。
        let bounds = crate::canvas::bounds(&a.doc["nodes"][1]);
        let pt = egui::pos2(
            bounds.right() - 10. - offset,
            bounds.top() + 39. + 4. * 22. + 29. + 13.5,
        ) * a.canvas.zoom
            + a.canvas.offset;
        gesture(&ctx, &mut a, pt, pt);
        let rows = &a.doc["nodes"][1]["widgets_values"][2];
        assert_eq!(rows[0]["strength"], m, "{offset} {pt:?} {}", a.status);
        assert_eq!(rows[0]["clipStrength"], c);
        assert_eq!(rows[1], initial[1]);
        states.push(rows.clone());
    }
    println!(
        "lora_weight_cases={}",
        json!({"initial":initial,"states":states})
    );
    for _ in 0..7 {
        a.history(false);
    }
    assert_eq!(a.doc, original);
    Ok(())
}

/// 使用画布的指针回放采集每次提交的列表，与上游 HTML 组件独立计算的值比较。
#[test]
fn lora_list_sequence() -> Result<()> {
    let ctx = Context::default();
    let mut a = App::lora_list_example()?;
    let initial = a.doc["nodes"][1]["widgets_values"][2].clone();
    let mut states = Vec::new();
    for frame in 0..36 {
        let mut raw = egui::RawInput::default();
        a.relink_input(&mut raw)?;
        tick(&ctx, &mut a, raw.events);
        if matches!(frame, 7 | 12 | 17 | 22 | 27) {
            states.push(a.doc["nodes"][1]["widgets_values"][2].clone());
        }
    }
    assert_eq!(a.doc, a.saved);
    println!(
        "lora_list_cases={}",
        json!({"initial":initial,"states":states})
    );
    Ok(())
}

/// 缩小列表只露出第一行，滚动后拖动同一位置应改第二条记录，不能移动节点或缩放。
#[test]
fn lora_list_overflow_and_cancel() -> Result<()> {
    let ctx = Context::default();
    let mut doc = stack_doc()?;
    doc["nodes"][1]["size"][1] = json!(174);
    let mut a = App::new(doc, None, String::new());
    a.canvas.focus_node = Some(1);
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let original = a.doc.clone();
    let z = a.canvas.zoom;
    let pt =
        (crate::canvas::bounds(&a.doc["nodes"][1]).min + vec2(95., 169.5)) * z + a.canvas.offset;
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::PointerMoved(pt), wheel(-1.)],
    );
    let end = pt + vec2(100., 0.);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    tick(&ctx, &mut a, vec![button(pt, true)]);
    tick(&ctx, &mut a, vec![egui::Event::PointerMoved(end)]);
    assert_eq!(a.doc, original);
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    tick(&ctx, &mut a, vec![button(end, false)]);
    assert_eq!(a.doc, original);
    assert!(a.undo.is_empty());
    // 窗口被切走时，不能因为系统稍后补发松开事件而提交旧预览。
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::PointerMoved(pt), button(pt, true)],
    );
    tick(&ctx, &mut a, vec![egui::Event::PointerMoved(end)]);
    let raw = egui::RawInput {
        focused: false,
        events: vec![egui::Event::WindowFocused(false), button(end, false)],
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            vec2(1440., 900.),
        )),
        ..Default::default()
    };
    ctx.run_ui(raw, |ui| a.ui(ui)).textures_delta.clear();
    assert_eq!(a.doc, original);
    assert!(a.undo.is_empty());
    tick(&ctx, &mut a, vec![egui::Event::WindowFocused(true)]);
    gesture(&ctx, &mut a, pt, end);
    let rows = &a.doc["nodes"][1]["widgets_values"][2];
    assert_eq!(rows[0]["strength"], "0.75");
    assert_eq!(rows[1]["strength"], 0.35);
    assert_eq!(rows[1]["clipStrength"], 0.35);
    assert_eq!(a.canvas.zoom, z);
    a.history(false);
    assert_eq!(a.doc, original);
    Ok(())
}

/// 从真实鼠标回放的最终列表开始，换成隔离服务已安装的第二个测试模型。
/// 逐项检查文件重开与执行图顺序，并用 1×1 前向结果证明禁用行也被批量调权。
#[test]
#[ignore = "仅限隔离的 LoRA Manager 合成模型服务"]
fn compat_upstream_fixture_lora_list() -> Result<()> {
    let base = std::env::var("BETTER_CUI_COMPAT_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅允许隔离回环服务");
    let ctx = Context::default();
    let mut replay = App::lora_list_example()?;
    for _ in 0..29 {
        let mut raw = egui::RawInput::default();
        replay.relink_input(&mut raw)?;
        tick(&ctx, &mut replay, raw.events);
    }
    let doc = parse(&serde_json::to_string(&replay.doc)?.replace("muted", "Studio/Amber"))?;
    let mut a = App::new(doc, None, base.clone());
    a.event(&ctx, Event::Catalog(backend::catalog(&base)?));
    let api = prompt::compile(&a.doc, &a.catalog)?;
    let rows = &api["2"]["inputs"]["loras"]["__value__"];
    assert_eq!(rows[0]["name"], "Studio/Amber");
    assert_eq!(rows[0]["strength"], 0.28);
    assert_eq!(rows[1]["name"], "unit");
    assert_eq!(rows[1]["clipStrength"], 0.44);
    let restored = crate::api_import::restore(&api, &a.catalog)?;
    assert_eq!(
        prompt::compile(&restored, &a.catalog)?["2"]["inputs"],
        api["2"]["inputs"]
    );
    a.start(true);
    drain_requests(&ctx, &mut a);
    assert!(a.status.starts_with("完成"), "{}", a.status);
    println!(
        "lora_list_backend model={} loaded={}",
        a.gallery.text["4"], a.gallery.text["5"]
    );
    assert_eq!(a.gallery.text["4"], "9.7800");
    assert!(a.gallery.text["5"].contains("<lora:Amber:0.28> <lora:unit:0.94:0.44>"));
    Ok(())
}
