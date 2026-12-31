//! 在父画布编辑提升的控件。用内建节点对照原版，用户图只统计端口，
//! 不保存、提交或输出用户的任何参数值。
use super::tests::{gesture, text_control, tick};
use super::*;
use crate::subgraph::{self, bindings::resolve};
use egui::Context;

fn fixture() -> Result<V> {
    let mut doc = parse(crate::SAMPLE)?;
    let mut scale = parse(include_str!("../../examples/upgrades.json"))?["nodes"][2].clone();
    scale["pos"] = json!([950, 160]);
    scale["inputs"] = json!([{"name":"image","type":"IMAGE","link":null},
        {"name":"upscale_method","type":"COMBO","link":null,"widget":{"name":"upscale_method"}},
        {"name":"scale_by","type":"FLOAT","link":null,"widget":{"name":"scale_by"}}]);
    scale["outputs"][0]["links"] = json!([]);
    doc["nodes"][5]["pos"] = json!([1300, 160]);
    let idx = insert(&mut doc, scale)?;
    connect(&mut doc, (4, 0), (idx, 0))?;
    connect(&mut doc, (idx, 0), (5, 0))?;
    let (mut doc, _) = subgraph::pack(&doc, None, &[5, 6], &Default::default())?;
    let j = list(&graph(&doc, Some(0))["nodes"])
        .iter()
        .position(|n| n["id"] == 7)
        .unwrap();
    for slot in [1, 2] {
        doc = subgraph::promote(&doc, 0, j, slot, true, &V::Null)?;
    }
    let n = &mut doc["nodes"][5];
    n["title"] = json!("子图 · 缩放与预览");
    n["pos"] = json!([950, 68]);
    n["size"] = json!([344, 436]);
    let g = graph_mut(&mut doc, Some(0));
    g["name"] = json!("图像缩放");
    g["inputs"][1]["label"] = json!("插值算法");
    g["inputs"][2]["label"] = json!("缩放倍数");
    Ok(doc)
}
fn catalog() -> V {
    json!({"ImageScaleBy":{"input":{"required":{"upscale_method":[["bilinear","bicubic","lanczos"]],"scale_by":["FLOAT",{"min":0.01,"max":8}]}}}})
}

#[test]
fn binding_compressed_and_nested() -> Result<()> {
    let cat = catalog();
    let mut doc = fixture()?;
    let (mut nested, _) = subgraph::pack(&doc, Some(0), &[1], &Default::default())?;
    let read = |d: &V| {
        resolve(subgraphs(d), &d["nodes"][5], "upscale_method", &cat).map(|b| {
            (
                b.field.to_string(),
                b.label.to_string(),
                prompt::options(b.spec).len(),
            )
        })
    };
    let expected = Some(("upscale_method".to_owned(), "插值算法".to_owned(), 3));
    assert_eq!(read(&nested), expected);
    doc["nodes"][5]["inputs"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    assert_eq!(read(&doc), expected);
    // 断掉反向索引，绝不借用其他实例或临近参数的选项。
    graph_mut(&mut doc, Some(0))["inputs"][1]["linkIds"] = json!([99999]);
    assert!(read(&doc).is_none());
    let class = nested["nodes"][5]["type"].clone();
    graph_mut(&mut nested, Some(0))["nodes"][1]["type"] = class;
    assert!(read(&nested).is_none());
    Ok(())
}

fn click(ctx: &Context, app: &mut App, label: &str, x: f32) {
    for _ in 0..3 {
        tick(ctx, app, vec![]);
    }
    let at = text_control(ctx, app, label, x);
    gesture(ctx, app, at, at);
}

#[test]
fn binding_combo_both_editors_undo_and_search() -> Result<()> {
    let doc = fixture()?;
    let ctx = Context::default();
    let mut app = App::new(doc.clone(), None, String::new());
    app.event(&ctx, Event::Catalog(catalog()));
    app.inspect_node("8")?;
    click(&ctx, &mut app, "bilinear", 1100.);
    click(&ctx, &mut app, "bicubic", 1000.);
    assert_eq!(
        app.doc["nodes"][5]["widgets_values_named"]["upscale_method"],
        "bicubic"
    );
    assert_eq!(subgraphs(&app.doc), subgraphs(&doc));
    app.history(false);
    assert_eq!(app.doc, doc);
    app.inspector = false;
    app.canvas.selected = vec![5];
    let mut cat = catalog();
    cat["ImageScaleBy"]["input"]["required"]["upscale_method"][0] = json!(
        (0..200)
            .map(|i| format!("filter-{i:03}"))
            .collect::<Vec<_>>()
    );
    app.event(&ctx, Event::Catalog(cat));
    app.action(Action::Widget(5, 0, egui::pos2(1090., 220.)))?;
    click(&ctx, &mut app, "bilinear", 1080.);
    click(&ctx, &mut app, "搜索选项", 1080.);
    tick(&ctx, &mut app, vec![egui::Event::Text("TER-199".into())]);
    click(&ctx, &mut app, "filter-199", 1080.);
    assert_eq!(app.doc["nodes"][5]["widgets_values"][0], "filter-199");
    assert_eq!(
        app.doc["nodes"][5]["widgets_values_named"]["upscale_method"],
        "filter-199"
    );
    Ok(())
}

#[test]
fn binding_inline_multiline_and_named_values() -> Result<()> {
    let mut d = empty_workflow();
    let i = insert(
        &mut d,
        json!({"type":"PrimitiveStringMultiline","mode":0,"pos":[0,0],"size":[340,226],"inputs":[{"name":"value","type":"STRING","link":null,"widget":{"name":"value"}}],"outputs":[{"name":"STRING","type":"STRING","links":[]}],"widgets_values":[""]}),
    )?;
    let (d, _) = subgraph::pack(&d, None, &[i], &Default::default())?;
    let mut d = subgraph::promote(&d, 0, 0, 0, true, &V::Null)?;
    d["nodes"][0]["size"] = json!([360, 260]);
    let mut a = App::new(d.clone(), None, String::new());
    let ctx = Context::default();
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let at = a.canvas.fields[0].rect.center();
    gesture(&ctx, &mut a, at, at);
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::Paste("第一行\n第二行".to_string())],
    );
    assert_eq!(
        a.doc["nodes"][0]["widgets_values_named"]["value"],
        "第一行\n第二行"
    );
    assert_eq!(subgraphs(&a.doc), subgraphs(&d));
    a.history(false);
    assert_eq!(a.doc, d);
    Ok(())
}

#[test]
fn binding_local_and_live() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER").unwrap_or_default();
    let live = base == "http://127.0.0.1:18189";
    let catalog = if live {
        backend::catalog(&base)?
    } else {
        catalog()
    };
    if let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        let mut c = [0; 6];
        for p in std::fs::read_dir(dir)? {
            let p = p?.path();
            if p.extension()
                .is_none_or(|s| !s.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let d = load(&p)?;
            c[0] += 1;
            let defs = subgraphs(&d);
            for n in std::iter::once(&d)
                .chain(defs)
                .flat_map(|g| list(&g["nodes"]))
            {
                if !defs.iter().any(|g| g["id"] == n["type"]) {
                    continue;
                }
                let names = prompt::names(n, &V::Null);
                if names.is_empty() {
                    continue;
                }
                c[1] += 1;
                for field in names {
                    c[2] += 1;
                    if let Some(b) = resolve(defs, n, &field, &catalog) {
                        c[3] += 1;
                        c[4] += usize::from(!b.spec.is_null());
                        c[5] += usize::from(b.multiline());
                    }
                }
            }
            assert!(load(&p)? == d);
        }
        println!(
            "binding_local files={} instances={} fields={} resolved={} typed={} multiline={} submitted=0",
            c[0], c[1], c[2], c[3], c[4], c[5]
        );
    }
    let doc = fixture()?;
    let dir = std::env::var_os("BETTER_CUI_BINDING_CASES").map(PathBuf::from);
    if let Some(dir) = &dir {
        save(&doc, &dir.join("bindings.json"))?;
    }
    if !live {
        return Ok(());
    }
    let mut app = App::new(doc.clone(), None, base.clone());
    let ctx = Context::default();
    app.event(&ctx, Event::Catalog(catalog));
    app.inspect_node("8")?;
    click(&ctx, &mut app, "bilinear", 1100.);
    click(&ctx, &mut app, "lanczos", 1000.);
    assert_eq!(subgraphs(&app.doc), subgraphs(&doc));
    let edited = parse(&app.doc.to_string())?;
    let api = prompt::compile(&edited, &app.catalog)?;
    assert_eq!(api["8:7"]["inputs"]["upscale_method"], "lanczos");
    if let Some(dir) = &dir {
        save(&edited, &dir.join("selected.json"))?;
    }
    // 模拟输入会丢弃字体纹理增量。渲染端从重开的文档创建自己的上下文。
    let mut cpu = crate::native::Cpu::new();
    let mut reopened = App::new(edited.clone(), None, base.clone());
    reopened.event(&cpu.ctx, Event::Catalog(app.catalog));
    let mut app = reopened;
    app.inspector = true;
    app.canvas.selected.push(5);
    let done = backend::execute(&base, &edited, &api, |e| app.event(&cpu.ctx, e))?;
    app.event(&cpu.ctx, done);
    app.canvas.fit = true;
    let path = dir.map(|p| p.join("bindings.png"));
    cpu.snapshot(&mut app, path.as_deref())?;
    assert_eq!(app.gallery.nodes["8:6"][0].thumb.resolution(), [384, 256]);
    assert_eq!(app.doc, edited);
    println!(
        "binding_cpu instance=8 source=8:7 selected=lanczos size=384x256 shared_definition=unchanged"
    );
    Ok(())
}
