//! 颜色属于工作流外观。实际用户图只在内存中解析，不打印名称或控件内容。
use super::layout_tests::{context, pick};
use super::tests::{gesture, tick};
use super::*;
use crate::canvas::colors::{PALETTE, group_title, parse_color};
use egui::{Context, pos2};

const DOC: &str = include_str!("../../examples/colors.json");

#[test]
fn rgba_channels_and_group_titles() {
    let value = C::from_rgba_unmultiplied(38, 73, 116, 179);
    for s in [
        "rgba(38, 73, 116, 0.7)",
        " RGB(38 73 116 / 70%) ",
        "#264974b3",
    ] {
        assert_eq!(parse_color(s), Some(value), "{s}");
    }
    assert_eq!(
        parse_color("rgba(24,24,27,.9)"),
        Some(C::from_rgba_unmultiplied(24, 24, 27, 230))
    );
    assert_eq!(
        parse_color("rgb(-1,255,300)"),
        Some(C::from_rgb(0, 255, 255))
    );
    assert_eq!(
        parse_color("rgb(100% 0% 50%)"),
        Some(C::from_rgb(255, 0, 128))
    );
    assert_eq!(parse_color("#233"), Some(C::from_rgb(34, 51, 51)));
    for bad in [
        "rgba(1,2)",
        "rgb(1 2 3 4)",
        "rgba(NaN,1,2,3)",
        "rgb(1,2 3)",
        "rgb(1,2,3,4,5)",
        "rgba(1,2,3,)",
        "#👋",
        "rgb(1 2 3 / 1 / 2)",
    ] {
        assert!(parse_color(bad).is_none(), "{bad}");
    }
    assert_eq!(group_title(C::from_gray(68)), C::from_gray(130));
    assert_eq!(
        group_title(C::from_rgb(51, 51, 85)),
        C::from_rgb(128, 128, 149)
    );
}

fn setup() -> Result<(Context, App)> {
    let ctx = Context::default();
    let mut a = App::new(parse(DOC)?, None, String::new());
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    Ok((ctx, a))
}

#[test]
fn color_menu_nodes_groups_and_history() -> Result<()> {
    let (ctx, mut a) = setup()?;
    let original = a.doc.clone();
    a.canvas.selected = vec![1, 0];
    let screen = |a: &App, x, y| pos2(x, y) * a.canvas.zoom + a.canvas.offset;
    let pos = screen(&a, 84., -15.);
    context(&ctx, &mut a, pos);
    pick(&ctx, &mut a, "节点颜色", "紫色");
    let mut expected = original.clone();
    for i in [0, 1] {
        expected["nodes"][i]["color"] = json!("#323");
        expected["nodes"][i]["bgcolor"] = json!("#535");
    }
    assert!(a.doc == expected && a.undo.len() == 1);
    a.action(Action::Color(PALETTE[6]))?;
    assert_eq!(a.undo.len(), 1);
    a.history(false);
    assert!(a.doc == original);
    a.history(true);
    assert!(a.doc == expected);
    let at = screen(&a, 40., -80.);
    context(&ctx, &mut a, at);
    pick(&ctx, &mut a, "分组颜色", "黄色");
    expected["groups"][0]["color"] = json!("#b58b2a");
    assert!(a.doc == expected && a.undo.len() == 2);
    a.action(Action::Color(PALETTE[9]))?;
    assert!(a.g()["groups"][0].get("color").is_none());
    a.history(false);
    assert!(a.doc == expected);
    a.history(false);
    a.history(false);
    assert!(a.doc == original);
    Ok(())
}

#[test]
fn color_scope_noop_and_stale_selection() -> Result<()> {
    let mut a = App::new(
        parse(include_str!("../../examples/subgraph.json"))?,
        None,
        String::new(),
    );
    a.navigate(Some(0));
    let original = a.doc.clone();
    a.canvas.selected = vec![0, 999];
    assert!(a.action(Action::Color(PALETTE[0])).is_err());
    assert!(a.doc == original && a.undo.is_empty());
    a.canvas.selected = vec![0, 1];
    a.action(Action::Color(PALETTE[1]))?;
    assert!(a.doc["nodes"] == original["nodes"] && a.g()["nodes"][0]["bgcolor"] == "#593930");
    a.action(Action::Color(PALETTE[9]))?;
    assert!(a.g()["nodes"][1].get("color").is_none());
    assert!(a.g()["nodes"][1].get("bgcolor").is_none());
    a.history(false);
    a.history(false);
    assert!(a.doc == original && a.redo.len() == 2);
    Ok(())
}

#[test]
fn resize_group_pointer_clamps_and_respects_pin() -> Result<()> {
    let (ctx, mut a) = setup()?;
    let original = a.doc.clone();
    let at = pos2(1276., 429.) * a.canvas.zoom + a.canvas.offset;
    let camera = a.camera();
    gesture(&ctx, &mut a, at, at - vec2(640., 420.) * camera.1);
    let mut expected = original.clone();
    expected["groups"][2]["bounding"][2] = json!(140.0);
    expected["groups"][2]["bounding"][3] = json!(80.0);
    assert!(a.doc == expected && a.camera() == camera);
    assert_eq!(a.undo.len(), 1);
    a.history(false);
    assert!(a.doc == original);
    for key in ["locked", "pinned"] {
        if key == "locked" {
            a.edit()["groups"][2]["locked"] = json!(true);
        } else {
            a.edit()["groups"][2]["locked"] = json!(false);
            a.edit()["groups"][2]["flags"]["pinned"] = json!(true);
        }
        let pinned = a.doc.clone();
        gesture(&ctx, &mut a, at, at + vec2(50., 40.));
        assert!(a.doc == pinned && a.camera() == camera && a.redo.len() == 1);
    }
    Ok(())
}

/// 原版插件可使用 CSS 函数。扫描所有作用域并在内存改色、撤销，检查无关字段。
#[test]
fn color_local_workflows() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut graphs, mut nodes, mut groups, mut colors, mut rgba, mut unknown) = (0, 0, 0, 0, 0, 0);
    for item in std::fs::read_dir(dir)? {
        let p = item?.path();
        if !p
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&p)?;
        for g in std::iter::once(&doc).chain(subgraphs(&doc)) {
            graphs += 1;
            nodes += list(&g["nodes"]).len();
            groups += list(&g["groups"]).len();
            for n in list(&g["nodes"]).iter().chain(list(&g["groups"])) {
                for k in ["color", "bgcolor"] {
                    if let Some(s) = n[k].as_str() {
                        colors += 1;
                        rgba += usize::from(s.starts_with("rgba("));
                        unknown += usize::from(parse_color(s).is_none());
                    }
                }
            }
            let ids = (0..list(&g["nodes"]).len()).collect::<Vec<_>>();
            if !ids.is_empty() {
                let mut a = App::new(g.clone(), None, String::new());
                a.canvas.selected = ids;
                a.action(Action::Color(PALETTE[4]))?;
                a.history(false);
                assert!(a.doc == *g);
            }
        }
    }
    println!(
        "color_local graphs={graphs} nodes={nodes} groups={groups} fields={colors} rgba={rgba} unknown={unknown}"
    );
    Ok(())
}

/// 浏览器桥只接收合成用例输入和动作。期望颜色、重新加载和执行图比对均留在原版进程。
#[test]
fn color_browser_bridge() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_COLOR_CASES") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let cases: V = serde_json::from_slice(&std::fs::read(dir.join("input.json"))?)?;
    let mut result = vec![];
    for c in list(&cases) {
        let doc = validate(c["doc"].clone())?;
        let mut a = App::new(doc.clone(), None, String::new());
        if let [w, h] = list(&c["resize"]) {
            a.checkpoint();
            a.action(Action::GroupSize(0, vec2(num(w), num(h))))?;
        } else {
            let tone = PALETTE
                .iter()
                .find(|p| p.id == c["tone"])
                .context("预设不存在")?;
            if c["group"] == true {
                let plan = tone.plan(&doc, &[], Some(0))?;
                if plan.len() > 0 {
                    a.checkpoint();
                    plan.apply(a.edit());
                }
            } else {
                a.canvas.selected = vec![0, 1, 2];
                a.action(Action::Color(*tone))?;
            }
        }
        let next = a.doc.clone();
        a.history(false);
        assert!(a.doc == doc);
        result.push(next);
    }
    write_new_json(&dir.join("result.json"), &V::Array(result))?;
    Ok(())
}
