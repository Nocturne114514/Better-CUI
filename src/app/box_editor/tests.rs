//! 指针事件既走节点内画布，也走放大布局页。浏览器脚本使用相同的图像像素轨迹，
//! 合成工作流无需模型。只在显式选择项目隔离服务时才测试队列。
use super::*;
use crate::app::tests::{gesture, text_control, tick};
use egui::{Context, pos2};
const DEMO: &str = include_str!("../../../examples/boxes.json");

fn setup() -> Result<(Context, App)> {
    let ctx = Context::default();
    let mut a = App::new(parse(DEMO)?, None, String::new());
    for _ in 0..4 {
        tick(&ctx, &mut a, vec![]);
    }
    Ok((ctx, a))
}

fn click(ctx: &Context, a: &mut App, name: &str) {
    for _ in 0..3 {
        tick(ctx, a, vec![]);
    }
    let at = text_control(ctx, a, name, 0.);
    gesture(ctx, a, at, at);
}

fn drag(ctx: &Context, a: &mut App, r: Rect, points: [f32; 4]) {
    let at = |x, y| r.min + vec2(x / 1024., y / 768.) * r.size();
    let [x, y, u, v] = points;
    gesture(ctx, a, at(x, y), at(u, v));
}

fn thumbnail(a: &App) -> Rect {
    let n = &a.doc["nodes"][0];
    let r = crate::canvas::bounds(n);
    let z = a.canvas.zoom;
    let origin = r.min * z + a.canvas.offset;
    // 三行数据端口，两行数值，一行标题。此处独立推算，避免仅测绘制函数本身。
    let area = Rect::from_min_max(
        origin + vec2(10., 39. + 22. * 5. + 20.) * z,
        origin + (r.size() - Vec2::splat(10.)) * z,
    );
    boxes::fit(area, vec2(1024., 768.))
}

#[test]
fn box_layout_canvas_and_draft() -> Result<()> {
    let (ctx, mut a) = setup()?;
    let before = a.doc.clone();
    let frame = thumbnail(&a);
    drag(&ctx, &mut a, frame, [512., 288., 736., 416.]);
    assert_eq!(a.doc["nodes"][0]["pos"], before["nodes"][0]["pos"]);
    assert_eq!(list(&a.doc["nodes"][0]["widgets_values"][2]).len(), 4);
    assert_eq!(a.undo.len(), 1);
    let b = &a.doc["nodes"][0]["widgets_values"][2][3];
    assert_eq!(
        boxes::bounds(b),
        Some(Rect::from_min_size(pos2(512., 288.), vec2(224., 128.)))
    );
    a.history(false);
    assert_eq!(a.doc, before);
    a.history(true);
    let four = a.doc.clone();
    let frame = thumbnail(&a);
    drag(&ctx, &mut a, frame, [624., 352., 624., 352.]);
    assert_eq!(a.boxes.as_ref().unwrap().selected, Some(3));
    let view = a.boxes.as_ref().unwrap().frame;
    drag(&ctx, &mut a, view, [624., 352., 688., 352.]);
    drag(&ctx, &mut a, view, [800., 416., 928., 448.]);
    assert_eq!(
        boxes::bounds(&a.boxes.as_ref().unwrap().items()[3]),
        Some(Rect::from_min_size(pos2(576., 288.), vec2(352., 160.)))
    );
    // 区域列表也包含“文字”二字。精确点类型按钮，避免切到已有的标题区域。
    click(&ctx, &mut a, "文字区域");
    assert!(a.boxes.as_ref().unwrap().items()[3]["metadata"]["type"] == "text");
    click(&ctx, &mut a, "+ 颜色");
    click(&ctx, &mut a, "上移");
    assert_eq!(a.boxes.as_ref().unwrap().selected, Some(2));
    click(&ctx, &mut a, "撤销");
    assert_eq!(a.boxes.as_ref().unwrap().selected, Some(3));
    click(&ctx, &mut a, "重做");
    assert!(a.doc == four);
    click(&ctx, &mut a, "应用到节点");
    assert!(a.boxes.is_none());
    let v = &a.doc["nodes"][0]["widgets_values"][2];
    assert_eq!(v[2]["metadata"]["type"], "text");
    assert_eq!(v[2]["metadata"]["palette"][0], "#72bdff");
    assert_eq!(
        v,
        &a.doc["nodes"][0]["widgets_values_named"]["editor_state"]
    );
    assert_eq!(v[3], before["nodes"][0]["widgets_values"][2][2]);
    a.history(false);
    assert!(a.doc == four);
    a.open_boxes(0, Some(0))?;
    click(&ctx, &mut a, "删除");
    click(&ctx, &mut a, "返回画布");
    click(&ctx, &mut a, "放弃并返回");
    assert!(a.boxes.is_none() && a.doc == four);
    Ok(())
}

#[test]
fn box_layout_constraints_and_conflicts() -> Result<()> {
    let (_, mut a) = setup()?;
    let mut n = a.doc["nodes"][0].clone();
    n["widgets_values"][3] = json!([{"cached":true}]);
    n["widgets_values"][2][0]["metadata"]["extension"] = json!(9007199254740993_u64);
    let r = Rect::from_min_size(Pos2::ZERO, vec2(1024., 768.));
    let h = Hold::begin(0, &n, r, pos2(160., 220.), None, false).unwrap();
    h.finish(&mut n, pos2(-123., -12.), true)?;
    assert_eq!(n["widgets_values"][2][0]["x"], 0);
    assert_eq!(
        n["widgets_values"][2][0]["metadata"]["extension"],
        9007199254740993_u64
    );
    assert_eq!(n["widgets_values"][3], json!([{"cached":true}]));
    assert!(h.finish(&mut n, pos2(400., 300.), false).is_err());
    let before = n.clone();
    let tiny = Hold::begin(0, &n, r, pos2(730., 420.), None, false).unwrap();
    tiny.finish(&mut n, pos2(731., 421.), false)?;
    assert!(n == before);
    let inv = Hold::begin(0, &n, r, pos2(730., 420.), None, false).unwrap();
    inv.finish(&mut n, pos2(521., 315.), false)?;
    assert_eq!(n["widgets_values"][2][3]["width"], 209);
    n["inputs"] = json!([{"name":"width","link":1}]);
    assert!(boxes::check(&n).is_err());
    a.open_boxes(0, None)?;
    let mut e = a.boxes.take().unwrap();
    e.remove(1);
    a.doc["nodes"][0]["title"] = json!("已更改");
    assert!(e.apply(&mut a).is_err());
    assert!(a.undo.is_empty());
    Ok(())
}

/// 浏览器脚本提供合成轨迹和每一步的原版数组。两种视图均核对盒子和完整元数据。
#[test]
fn box_layout_browser() -> Result<()> {
    let Some(path) = std::env::var_os("BETTER_CUI_BOX_CASES") else {
        return Ok(());
    };
    let cases: V = serde_json::from_slice(&std::fs::read(path)?)?;
    for expanded in [false, true] {
        let (ctx, mut a) = setup()?;
        if expanded {
            a.open_boxes(0, Some(0))?;
            for _ in 0..4 {
                tick(&ctx, &mut a, vec![]);
            }
        }
        for (j, row) in list(&cases).iter().enumerate() {
            let frame = a
                .boxes
                .as_ref()
                .map(|e| e.frame)
                .unwrap_or_else(|| thumbnail(&a));
            drag(
                &ctx,
                &mut a,
                frame,
                serde_json::from_value(row["drag"].clone())?,
            );
            let node = a.boxes.as_ref().map_or(&a.doc["nodes"][0], |e| &e.draft);
            assert_eq!(
                node["widgets_values"][2], row["expected"],
                "expanded={expanded} step={j}"
            );
        }
    }
    Ok(())
}
