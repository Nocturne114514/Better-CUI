//! 从真实文本框和候选按钮进入，确保 Ctrl+Enter、Tab、Esc 不会
//! 同时触发全局动作。每次应用都必须能独立撤销并保留原版隐藏字段。
use super::tests::{gesture, text_control, tick};
use super::*;
use egui::{Context, Event as Input, Modifiers};

fn scenario(id: &str) -> Result<(App, Context)> {
    let mut a = App::new(
        parse(include_str!("../../examples/lora-stack.json"))?,
        None,
        String::new(),
    );
    let info: V = serde_json::from_str(include_str!(
        "../../scripts/compat/lora-completion-catalog.json"
    ))?;
    a.use_snapshot(info)?;
    a.inspect_node(id)?;
    let ctx = Context::default();
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    Ok((a, ctx))
}
fn press(a: &mut App, ctx: &Context, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        tick(
            ctx,
            a,
            vec![Input::Key {
                key,
                modifiers,
                pressed,
                physical_key: None,
                repeat: false,
            }],
        );
    }
}
fn click(a: &mut App, ctx: &Context, s: &str) {
    let p = text_control(ctx, a, s, 1100.);
    gesture(ctx, a, p, p);
}

#[test]
fn lora_completion_keyboard_accept_apply_undo() -> Result<()> {
    for accept in [Key::Tab, Key::Enter] {
        let (mut a, ctx) = scenario("8")?;
        let old = a.doc.clone();
        click(&mut a, &ctx, "<lora:Studio/");
        press(&mut a, &ctx, Key::End, Modifiers::NONE);
        tick(&ctx, &mut a, vec![Input::Text(", wat".into())]);
        assert!(a.completion.visible());
        press(&mut a, &ctx, Key::Enter, Modifiers::COMMAND);
        assert!(a.completion.visible() && a.serial == 0);
        press(&mut a, &ctx, Key::ArrowDown, Modifiers::NONE);
        press(&mut a, &ctx, accept, Modifiers::NONE);
        assert!(!a.completion.visible() && a.doc == old && a.undo.is_empty());
        click(&mut a, &ctx, "应用标签");
        let values = &a.doc["nodes"][7]["widgets_values"];
        assert_eq!(values[2][1]["name"], "画材/Water_Lily");
        assert_eq!(values[0], old["nodes"][7]["widgets_values"][0]);
        assert_eq!(
            values[2][0]["name"],
            old["nodes"][7]["widgets_values"][2][0]["name"]
        );
        assert_eq!(a.undo.len(), 1);
        a.history(false);
        assert_eq!(a.doc, old);
    }
    Ok(())
}

#[test]
fn lora_completion_escape_click_and_refresh() -> Result<()> {
    let (mut a, ctx) = scenario("2")?;
    a.filter_parameters("water".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.completion.previewed, Some(6));
    press(&mut a, &ctx, Key::Escape, Modifiers::NONE);
    assert!(!a.completion.visible());
    assert_eq!(a.canvas.selected, [1]);
    click(&mut a, &ctx, "取消编辑");
    a.filter_parameters("water".into());
    tick(&ctx, &mut a, vec![]);
    click(&mut a, &ctx, "Water-Light");
    assert!(!a.completion.visible());
    click(&mut a, &ctx, "应用标签");
    let v = &a.doc["nodes"][1]["widgets_values"];
    assert_eq!(v[2][2]["name"], "画材/Water-Light");
    assert_eq!(v[2][1]["active"], false);
    assert_eq!(a.undo.len(), 1);
    a.filter_parameters("water".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.completion.previewed, Some(5));
    a.use_snapshot(json!({"LoraLoader":{"input":{},"output":[]}}))?;
    assert!(!a.completion.visible());
    a.filter_parameters("water".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.completion.previewed, Some(0));
    Ok(())
}

/// 对本机所有可编辑的 Loader 执行相同的显式输入、Tab 选中和应用流程。
/// 每次都从原图副本开始。只打印数量，不打印文件名、模型名和提示词。
#[test]
#[ignore = "需要指定本机工作流和节点目录快照"]
fn lora_completion_local_graphs() -> Result<()> {
    let root = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS").context("缺少工作流目录")?;
    let path = std::env::var_os("BETTER_CUI_IMPORT_CATALOG").context("缺少节点目录")?;
    let mut info: V = serde_json::from_slice(&std::fs::read(path)?)?;
    // 使用不会与用户文件重名的可控候选，避免依赖任何本机模型文件或启动推理。
    let options = &mut info["LoraLoader"]["input"]["required"]["lora_name"][0];
    options
        .as_array_mut()
        .context("需要模型候选数组")?
        .push(json!("BCUI-test/补全样本.safetensors"));
    let (mut files, mut loaders, mut rows) = (0, 0, 0);
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = crate::graph::load(&path)?;
        files += 1;
        for (idx, node) in list(&doc["nodes"]).iter().enumerate().filter(|(_, n)| {
            extensions::lora_list(text(&n["type"])) && !models::completion::linked(n)
        }) {
            let mut a = App::new(doc.clone(), None, String::new());
            a.use_snapshot(info.clone())?;
            a.inspect_node(&key(&node["id"]))?;
            let ctx = Context::default();
            a.filter_parameters("补全样".to_owned());
            for _ in 0..3 {
                tick(&ctx, &mut a, vec![]);
            }
            assert_eq!(a.completion.previewed, Some(1));
            press(&mut a, &ctx, Key::Tab, Modifiers::NONE);
            assert!(a.doc == doc && a.undo.is_empty());
            click(&mut a, &ctx, "应用标签");
            let fields = extensions::keys(node).context("需要 LoRA 列表")?;
            let original = extensions::rows(&node["widgets_values"], &fields);
            let after = extensions::rows(&a.doc["nodes"][idx]["widgets_values"], &fields);
            assert_eq!(after.len(), original.len() + 1);
            assert!(after.last().unwrap()["name"] == "BCUI-test/补全样本");
            assert!(after.starts_with(original), "已有 LoRA 行发生变化");
            rows += original.len();
            loaders += 1;
            a.history(false);
            assert!(a.doc == doc && a.serial == 0 && a.undo.is_empty());
        }
    }
    assert!(loaders > 0);
    println!(
        "local_lora_completion files={files} loaders={loaders} original_rows={rows} unchanged=true undo=match submitted=0"
    );
    Ok(())
}

/// 与属性面板同时存在时，弹窗的候选不能覆盖侧栏文本框或误关闭窗口。
#[test]
fn lora_completion_popup_focus_and_linked_input() -> Result<()> {
    let (mut a, ctx) = scenario("8")?;
    let original = a.doc.clone();
    a.widget = Some((7, 1, egui::pos2(510., 150.)));
    for _ in 0..4 {
        tick(&ctx, &mut a, vec![]);
    }
    let p = text_control(&ctx, &mut a, "<lora:Studio/", 500.);
    // 窗口是前景层，侧栏先绘制。以文本框所在行的窗口坐标点按。
    let at = if p.x < 1100. {
        p
    } else {
        egui::pos2(605., 256.)
    };
    gesture(&ctx, &mut a, at, at);
    press(&mut a, &ctx, Key::End, Modifiers::NONE);
    tick(&ctx, &mut a, vec![Input::Text(", water".into())]);
    assert!(a.completion.visible(), "popup text at {p:?}");
    press(&mut a, &ctx, Key::Escape, Modifiers::NONE);
    assert!(!a.completion.visible() && a.widget.is_some());
    assert_eq!(a.doc, original);
    a.widget = None;
    a.edit()["nodes"][7]["inputs"][0]["link"] = json!(5);
    a.filter_parameters("water".into());
    tick(&ctx, &mut a, vec![]);
    assert!(!a.completion.visible());
    Ok(())
}

/// 只提交仓库内的校准图。隔离插件的 Sage 补丁为一维线性层增加 7，
/// 若只修改可见文本而没有把候选写入实际列表，输出仍为 8.75。
#[test]
#[ignore = "仅限带合成秩一补丁的隔离服务"]
fn lora_completion_controlled_forward() -> Result<()> {
    let base = std::env::var("BETTER_CUI_COMPAT_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅限隔离回环服务");
    let ctx = Context::default();
    let mut a = App::new(
        parse(include_str!("../../examples/lora-stack.json"))?,
        None,
        base.clone(),
    );
    let info = backend::catalog(&base)?;
    ensure!(
        info["Lora Loader (LoraManager)"].is_object(),
        "缺少隔离节点"
    );
    a.event(&ctx, Event::Catalog(info));
    a.inspect_node("2")?;
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    a.filter_parameters("sage".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.completion.previewed, Some(1));
    press(&mut a, &ctx, Key::Tab, Modifiers::NONE);
    assert!(a.doc == a.saved && a.serial == 0);
    click(&mut a, &ctx, "应用标签");
    let api = prompt::compile(&a.doc, &a.catalog)?;
    assert_eq!(
        api["2"]["inputs"]["loras"]["__value__"][2]["name"],
        "Studio/Sage"
    );
    assert_eq!(api["2"]["inputs"]["loras"]["__value__"][1]["active"], false);
    a.start(true);
    super::tests::drain_requests(&ctx, &mut a);
    assert!(a.status.starts_with("完成"), "{}", a.status);
    assert_eq!(a.gallery.text["4"], "15.7500");
    println!(
        "lora_completion_forward expected=15.7500 observed={} muted_active=false enabled_delta=7",
        a.gallery.text["4"]
    );
    Ok(())
}

/// 隐藏窗口没有操作系统键盘焦点。切出、切回都不能丢弃文本或关闭候选。
#[test]
fn lora_completion_background_window() -> Result<()> {
    let (mut a, ctx) = scenario("2")?;
    a.filter_parameters("water".into());
    for focused in [false, false, false, true, true, false, true] {
        let raw = egui::RawInput {
            focused,
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| a.ui(ui)).textures_delta.clear();
        assert!(a.completion.visible());
        assert!(a.doc == a.saved && a.serial == 0);
    }
    assert!(a.completion.paints() >= 6);
    Ok(())
}

/// 使用原版 Python 搜索处理器的排除词查询，避免误把本地排序当成插件结果。
/// 在 UI 循环中等候后台响应，期间文档和执行队列必须维持原状。
#[test]
#[ignore = "需要隔离的原版插件搜索和推荐权重处理器"]
fn lora_completion_plugin_forward() -> Result<()> {
    let base = std::env::var("BETTER_CUI_COMPAT_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅限隔离回环服务");
    let ctx = Context::default();
    let mut a = App::new(
        parse(include_str!("../../examples/lora-stack.json"))?,
        None,
        base.clone(),
    );
    let info = backend::catalog(&base)?;
    ensure!(info[extensions::LOADER].is_object(), "缺少隔离节点");
    a.event(&ctx, Event::Catalog(info));
    a.inspect_node("2")?;
    let old = a.doc.clone();
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    click(&mut a, &ctx, "插件搜索");
    for (term, name, weight, clip) in [
        ("蓝色", "Studio/蓝色 #2", -0.5, 0.35),
        ("Paper -light -graphite", "Paper/Ink", 0.625, -0.25),
    ] {
        click(&mut a, &ctx, "<lora:unit:");
        // 窄侧栏会把两个标签折到不同行。Windows 的 End 仅跳到当前视觉行末，
        // Ctrl+End 才能保证新条目追加在已有禁用行之后。
        press(&mut a, &ctx, Key::End, Modifiers::CTRL);
        tick(&ctx, &mut a, vec![Input::Text(format!(", {term}"))]);
        assert!(a.completion.pending(&ctx), "未发起查询");
        press(&mut a, &ctx, Key::Enter, Modifiers::COMMAND);
        wait_reply(&mut a, &ctx);
        assert!(a.completion.visible(), "没有搜索结果");
        if term == "蓝色" {
            click(&mut a, &ctx, name);
        } else {
            press(&mut a, &ctx, Key::Tab, Modifiers::NONE);
        }
        wait_reply(&mut a, &ctx);
        assert!(a.doc == old && a.undo.is_empty() && a.serial == 0);
        click(&mut a, &ctx, "应用标签");
        let api = prompt::compile(&a.doc, &a.catalog)?;
        let rows = &api["2"]["inputs"]["loras"]["__value__"];
        assert_eq!(rows[1]["name"], "muted", "{rows}");
        assert_eq!(rows[1]["active"], false);
        assert_eq!(rows[2]["name"], name);
        assert_eq!(rows[2]["strength"], weight);
        assert_eq!(rows[2]["clipStrength"], clip);
        assert_eq!(rows[2]["expanded"], true);
        assert_eq!(a.undo.len(), 1);
        if term == "蓝色" {
            a.history(false);
            assert!(a.doc == old);
            for _ in 0..3 {
                tick(&ctx, &mut a, vec![]);
            }
        }
    }
    a.start(true);
    super::tests::drain_requests(&ctx, &mut a);
    assert!(a.status.starts_with("完成"), "{}", a.status);
    assert_eq!(a.gallery.text["4"], "11.2500");
    println!(
        "lora_completion_plugin unicode=ok negative_clip=ok undo=ok expected=11.2500 observed={}",
        a.gallery.text["4"]
    );
    Ok(())
}

fn wait_reply(a: &mut App, ctx: &Context) {
    let start = std::time::Instant::now();
    while a.completion.pending(ctx) {
        assert!(start.elapsed().as_secs() < 5, "等待插件响应超时");
        std::thread::sleep(std::time::Duration::from_millis(10));
        tick(ctx, a, vec![]);
    }
    tick(ctx, a, vec![]);
}

/// 每个输入和网络等待帧均走 CPU 光栅化。原生窗口的呈现另用 --probe --hidden 核对。
#[cfg(all(windows, feature = "metrics"))]
#[test]
#[ignore = "需要隔离插件服务和 DXGI 适配器"]
fn lora_completion_plugin_cpu() -> Result<()> {
    let base = std::env::var("BETTER_CUI_COMPAT_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅限隔离回环服务");
    let mut cpu = crate::native::Cpu::new();
    let mut meter = crate::metrics::Meter::new()?;
    let mut a = App::new(
        parse(include_str!("../../examples/lora-stack.json"))?,
        None,
        base.clone(),
    );
    a.event(&cpu.ctx, Event::Catalog(backend::catalog(&base)?));
    a.inspect_node("2")?;
    a.completion.enable_plugin_for_test();
    // 预填只用于取得编辑焦点，不能触发请求。其余字母逐帧输入。
    a.filter_parameters("P".into());
    fn draw(
        cpu: &mut crate::native::Cpu,
        a: &mut App,
        meter: &mut crate::metrics::Meter,
        events: Vec<Input>,
    ) -> Result<()> {
        let now = cpu.ctx.input(|i| i.time) + 0.016;
        cpu.camera_frame(a, now, events);
        meter.sample()
    }
    for _ in 0..4 {
        draw(&mut cpu, &mut a, &mut meter, vec![])?;
    }
    assert!(!a.completion.pending(&cpu.ctx));
    for ch in "aper".chars() {
        draw(
            &mut cpu,
            &mut a,
            &mut meter,
            vec![Input::Text(ch.to_string())],
        )?;
        assert!(a.completion.pending(&cpu.ctx));
    }
    for _ in 0..240 {
        draw(&mut cpu, &mut a, &mut meter, vec![])?;
        if a.completion.paints() >= 10 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    assert!(a.completion.paints() >= 10);
    if let Some(output) = std::env::var_os("BETTER_CUI_PLUGIN_SCREENSHOT") {
        cpu.snapshot(&mut a, Some(std::path::Path::new(&output)))?;
    }
    for pressed in [true, false] {
        draw(
            &mut cpu,
            &mut a,
            &mut meter,
            vec![Input::Key {
                key: Key::Tab,
                modifiers: Modifiers::NONE,
                pressed,
                physical_key: None,
                repeat: false,
            }],
        )?;
    }
    for _ in 0..240 {
        draw(&mut cpu, &mut a, &mut meter, vec![])?;
        if !a.completion.pending(&cpu.ctx) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    assert!(!a.completion.pending(&cpu.ctx) && !a.completion.visible());
    assert!(a.doc == a.saved && a.serial == 0);
    draw(&mut cpu, &mut a, &mut meter, vec![])?;
    meter.report()?;
    // 所有像素采样完成后，用原有事件辅助函数核实最终写入值。
    click(&mut a, &cpu.ctx, "应用标签");
    let row = &a.doc["nodes"][1]["widgets_values"][2][2];
    assert_eq!(row["name"], "Paper/Ink");
    assert_eq!(row["strength"], 0.625);
    assert_eq!(row["clipStrength"], -0.25);
    Ok(())
}
