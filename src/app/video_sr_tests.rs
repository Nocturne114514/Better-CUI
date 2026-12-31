//! 测试目录里的三类节点使用上游声明，只有内置 RIFE 合成图可以提交。
//! 真实视频图只检查字段、端口和生成的 API 输入，不读取其视频或执行模型。
use super::*;
use crate::video_sr::*;
const INTERPOLATE: &str = include_str!("../../examples/rife.json");
const ENLARGE: &str = include_str!("../../examples/recavsr.json");

fn message(n: &V) -> (&'static str, bool) {
    let meta = crate::controls::editor_meta(n, &V::Null);
    hint(n, &prompt::names(n, meta), &n["widgets_values"]).unwrap()
}

#[test]
fn video_sr_layout_and_connected_overrides() -> Result<()> {
    let mut doc = parse(ENLARGE)?;
    verify_links(&doc)?;
    let n = &mut doc["nodes"][2];
    let m = offline(n).unwrap();
    let made = prompt::create(UPSCALE, m, [0., 0.]);
    let keys = prompt::names(&made, m);
    assert_eq!(keys[3], "control_after_generate");
    assert_eq!(keys[8], "fps");
    assert_eq!(made["inputs"], {
        let mut ports = n["inputs"].clone();
        for p in ports.as_array_mut().unwrap() {
            p["link"] = V::Null;
        }
        ports
    });
    assert!(message(n).0.contains("音轨"));
    n["inputs"][2]["link"] = json!(42);
    assert!(message(n).1);
    n["inputs"][1]["link"] = V::Null;
    assert!(!message(n).1);
    n["widgets_values"][4] = json!("vae");
    assert!(message(n).1);
    // 从上游获得的 decoder 不应被遗留的本地选项覆盖。
    n["inputs"][7]["link"] = json!(17);
    assert!(!message(n).1);
    n["widgets_values"][3] = json!(1);
    assert!(offline(n).is_none());
    let n = &mut doc["nodes"][1];
    assert!(crate::models::target(n).is_some());
    n["widgets_values"][0] = json!("folder/flashdecoder.safetensors");
    assert!(message(n).1);
    Ok(())
}

#[test]
fn video_sr_rife_slots_and_skips() -> Result<()> {
    let mut doc = parse(INTERPOLATE)?;
    verify_links(&doc)?;
    let n = &mut doc["nodes"][3];
    let m = offline(n).unwrap();
    let made = prompt::create(RIFE, m, [0., 0.]);
    assert_eq!(made["inputs"][0]["name"], "frames");
    assert_eq!(made["inputs"][1]["name"], "optional_interpolation_states");
    assert_eq!(made["inputs"][2]["name"], "ckpt_name");
    assert_eq!(prompt::options(prompt::spec(m, "scale_factor")).len(), 5);
    assert!(!message(n).1);
    n["widgets_values"][0] = json!("rife426.pth");
    assert!(message(n).1);
    n["inputs"][6]["link"] = json!(7);
    assert!(!message(n).1);
    n["inputs"][1]["link"] = json!(8);
    assert!(message(n).0.contains("跳帧"));
    n["outputs"][0]["links"] = json!([]);
    assert!(message(n).1);
    Ok(())
}

#[test]
#[ignore = "需要已安装 RIFE 4.9 和 ReCaVSR 的隔离服务"]
fn video_sr_upstream() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅允许隔离服务");
    let m = backend::catalog(&base)?;
    fixture(&m)?;
    for class in [UPSCALE, LOAD] {
        ensure!(
            m[class]["python_module"] == "custom_nodes.better_reca_fixture",
            "缺少 ReCaVSR 测试插件"
        );
    }
    // 旧工作流本身就带有槽号，必须另测新建节点，才能发现默认值和排序偏差。
    let mut fresh = json!({});
    for class in [LOAD, UPSCALE, RIFE] {
        let n = prompt::create(class, &m[class], [0., 0.]);
        let inputs: Vec<_> = list(&n["inputs"])
            .iter()
            .map(|p| text(&p["name"]))
            .collect();
        let widgets: Vec<_> = prompt::names(&n, &m[class])
            .iter()
            .zip(list(&n["widgets_values"]))
            .map(|(k, v)| json!([k, v]))
            .collect();
        fresh[class] = json!([inputs, widgets]);
    }
    std::fs::write("target/rv-defaults.json", serde_json::to_vec(&fresh)?)?;
    let sr = prompt::compile(&parse(ENLARGE)?, &m)?;
    assert_eq!(sr["3"]["inputs"]["fps"], json!(["5", 2]));
    assert!(sr["3"]["inputs"].get("control_after_generate").is_none());
    if let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        let (mut nodes, mut named, mut linked) = (0, 0, 0);
        for entry in std::fs::read_dir(dir)? {
            let f = entry?;
            if !f.file_type()?.is_file()
                || !f
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let doc = load(&f.path())?;
            for g in std::iter::once(&doc).chain(subgraphs(&doc)) {
                for n in list(&g["nodes"])
                    .iter()
                    .filter(|n| supported(text(&n["type"])))
                {
                    let class = text(&n["type"]);
                    let keys = prompt::names(n, &m[class]);
                    assert_eq!(keys, prompt::names(n, offline(n).context("未知视频布局")?));
                    assert_eq!(keys.len(), list(&n["widgets_values"]).len());
                    for (j, k) in keys.iter().enumerate() {
                        if let Some(v) = n["widgets_values_named"].get(k) {
                            assert!(v == &n["widgets_values"][j], "控件序号 {j} 不符");
                            named += 1;
                        }
                    }
                    if class == UPSCALE && std::ptr::eq(&doc, g) {
                        let api = prompt::compile(&doc, &m)?;
                        let args = &api[key(&n["id"])]["inputs"];
                        for p in list(&n["inputs"]).iter().filter(|p| !p["link"].is_null()) {
                            let k = text(&p["name"]);
                            assert!(args[k].is_array(), "已接线字段应使用上游");
                            linked += 1;
                        }
                    }
                    nodes += 1;
                }
            }
        }
        println!("video_sr_local nodes={nodes} named={named} linked={linked} submitted=0");
    }
    for factor in [2, 4] {
        let mut doc = parse(INTERPOLATE)?;
        let node = &mut doc["nodes"][3];
        node["widgets_values"][2] = json!(factor);
        prompt::sync_named(node, &m[RIFE]);
        let api = prompt::compile(&doc, &m)?;
        let mut frames = Vec::new();
        backend::execute(&base, &doc, &api, |event| {
            if let Event::Output(id, img, _, _) = event
                && id == "5"
            {
                frames.push(img);
            }
        })?;
        assert_eq!(frames.len(), factor + 1);
        assert!(frames.iter().all(|img| img.resolution() == [256, 160]));
        // 确认首尾未被互换且中间没有直接复制输入帧。
        assert_eq!(frames[0].pixels()[0], C::from_rgb(23, 53, 89));
        assert_eq!(frames[factor].pixels()[0], C::from_rgb(242, 146, 103));
        for pair in frames.windows(2) {
            assert!(pair[0].pixels() != pair[1].pixels());
        }
        let rgb: Vec<_> = frames
            .iter()
            .flat_map(|img| img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]))
            .collect();
        std::fs::write(format!("target/rv-{factor}.rgb"), &rgb)?;
        println!(
            "video_sr_rife factor={factor} frames={} pixels={} endpoints=match",
            frames.len(),
            rgb.len() / 3
        );
    }
    Ok(())
}
