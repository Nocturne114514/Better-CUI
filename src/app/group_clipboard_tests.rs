//! 走标题命中、剪切、粘贴和删除的完整事件路径。
//! 测试版 publish 只发 egui 输出命令，不会写入桌面剪贴板。
use super::tests::{gesture, tick};
use super::*;
use egui::{Context, Event as Input, Modifiers, RawInput, Rect, pos2};

pub(super) fn copy(ctx: &Context, a: &mut App, event: Input) -> Option<String> {
    let mut frame = ctx.run_ui(
        RawInput {
            events: vec![event],
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
            ..Default::default()
        },
        |ui| a.ui(ui),
    );
    frame.textures_delta.clear();
    frame
        .platform_output
        .commands
        .into_iter()
        .find_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(s) => Some(s),
            _ => None,
        })
}

pub(super) fn press(ctx: &Context, a: &mut App, key: Key, command: bool) {
    for pressed in [true, false] {
        let modifiers = if command && pressed {
            Modifiers::COMMAND
        } else {
            Modifiers::NONE
        };
        tick(
            ctx,
            a,
            vec![
                Input::ModifiersChanged(modifiers),
                Input::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                },
            ],
        );
    }
}

#[test]
fn clipboard_group_title_preserves_contents() -> Result<()> {
    let ctx = Context::default();
    let mut doc = empty_workflow();
    doc["nodes"] = json!([{"id":1,"type":"StringConcatenate","pos":[281,301],"size":[200,150],"flags":{"pinned":true}}]);
    doc["groups"] = json!([
        {"id":1,"title":"外层","bounding":[203,113,600,540],"flags":{},"custom":[42]},
        {"id":2,"title":"内层","bounding":[241,185,470,414],"flags":{}}
    ]);
    let mut a = App::new(doc.clone(), None, String::new());
    a.canvas.fit = false;
    a.canvas.zoom = 1.;
    a.canvas.offset = vec2(60., 80.);
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let start = pos2(280., 128.) + a.canvas.offset;
    gesture(&ctx, &mut a, start, start);
    assert_eq!(a.canvas.group_selection(), Some(0));
    let data = copy(&ctx, &mut a, Input::Copy).context("未收到分组复制命令")?;
    let payload: V = serde_json::from_str(&data)?;
    assert_eq!(payload["groups"], json!([doc["groups"][0]]));
    assert_eq!(payload["nodes"], json!([]));
    assert!(a.undo.is_empty());
    assert_eq!(copy(&ctx, &mut a, Input::Cut), Some(data.clone()));
    let mut remaining = doc.clone();
    remaining["groups"].as_array_mut().unwrap().remove(0);
    assert_eq!(a.doc, remaining);
    press(&ctx, &mut a, Key::Z, true);
    assert_eq!(a.doc, doc);
    let at = pos2(520., 360.) + a.canvas.offset;
    tick(
        &ctx,
        &mut a,
        vec![
            Input::PointerMoved(at),
            crate::clipboard::connected_key(),
            Input::Paste(data),
        ],
    );
    assert_eq!(a.canvas.group_selection(), Some(2));
    assert_eq!(pair(&a.doc["groups"][2]["bounding"]), [520., 360.]);
    assert_eq!(a.doc["groups"][2]["custom"], json!([42]));
    let pasted = a.doc.clone();
    press(&ctx, &mut a, Key::D, true);
    assert_eq!(a.canvas.group_selection(), Some(3));
    assert_eq!(pair(&a.doc["groups"][3]["bounding"]), [552., 392.]);
    press(&ctx, &mut a, Key::Backspace, false);
    assert_eq!(a.doc, pasted);
    assert_eq!(a.undo.len(), 3);
    for _ in 0..3 {
        a.history(false);
    }
    assert_eq!(a.doc, doc);
    Ok(())
}

#[test]
fn clipboard_group_only_select_all_and_invalid_cut() -> Result<()> {
    let ctx = Context::default();
    let mut doc = empty_workflow();
    doc["groups"] = json!([{"id":4,"bounding":[10,20,300,400],"flags":{"pinned":true}},{"id":5,"bounding":[70,90,180,120]}]);
    let mut a = App::new(doc.clone(), None, String::new());
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    press(&ctx, &mut a, Key::A, true);
    assert_eq!(a.canvas.selected_groups(), &BTreeSet::from([0, 1]));
    press(&ctx, &mut a, Key::D, true);
    assert_eq!(a.canvas.selected_groups(), &BTreeSet::from([2, 3]));
    assert_eq!(a.doc["groups"][2]["bounding"], doc["groups"][0]["bounding"]);
    assert_eq!(pair(&a.doc["groups"][3]["bounding"]), [102., 122.]);
    press(&ctx, &mut a, Key::Delete, false);
    assert_eq!(a.doc, doc);
    a.canvas.select_groups(1..3);
    assert!(copy(&ctx, &mut a, Input::Cut).is_none());
    assert_eq!(a.doc, doc);
    a.canvas.select_groups(0..2);
    a.doc["groups"][1]["bounding"][2] = json!(-50);
    let invalid = a.doc.clone();
    assert!(copy(&ctx, &mut a, Input::Cut).is_none());
    tick(&ctx, &mut a, vec![Input::Paste(invalid.to_string())]);
    assert_eq!(a.doc, invalid);
    assert_eq!(a.undo.len(), 2);
    Ok(())
}
