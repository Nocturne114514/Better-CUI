//! 文件操作只对本次启动、带已知合成样例的临时服务执行。普通回归不访问用户目录。
use super::*;
use crate::app::tests::{gesture, text_control, tick};
use egui::Context;
use std::time::Instant;
const BASE: &str = "http://127.0.0.1:18191";

#[test]
fn library_paths_filtering_and_folder_scope() {
    for path in [
        "../x.json",
        "/a.json",
        "X:/a.json",
        "a\\b.json",
        "b//c.json",
        "a/%2e%2e/c.json",
        "CON.json",
        "a. /file.json",
        "x.txt",
        "x\n.json",
    ] {
        assert!(!client::valid(path), "{path}");
    }
    for path in ["中文/图 1+#5.json", "100% 草图.JSON", "layer.v2.json"] {
        assert!(client::valid(path));
    }
    let mut lib = Library::default();
    for (i, p) in [
        "ABC/x.json",
        "ABC/y/图 2.json",
        "abc.json",
        "单独.JSON",
        "abc test.json",
    ]
    .iter()
    .enumerate()
    {
        lib.entries.push(client::Entry {
            name: p.to_string(),
            modified: i as u64,
            size: 5,
        });
    }
    lib.rebuild();
    assert!(matches!(&lib.rows[0],Row::Folder(name,2) if name=="ABC"));
    assert_eq!(lib.rows.len(), 4);
    lib.recent = true;
    lib.query = "abc".into();
    lib.rebuild();
    assert_eq!(lib.rows.len(), 4);
    assert!(matches!(lib.rows[0], Row::File(4)));
    lib.folder = "ABC/".into();
    lib.query = "2 图".into();
    lib.rebuild();
    assert!(matches!(&lib.rows[..], [Row::File(1)]));
    lib.parent();
    assert!(lib.folder.is_empty() && lib.query.is_empty());
}
#[test]
fn library_offline_and_late_response() {
    let ctx = Context::default();
    let mut app = App::new(empty_workflow(), None, BASE.into());
    app.remote = Some(Remote {
        profile: Profile::default(),
        base: BASE.into(),
        name: "图.json".into(),
        original: None,
    });
    app.base = "http://127.0.0.1:1".into();
    assert!(app.library_save(None, false).is_err());
    assert!(!app.busy && app.library.pending.is_none());
    app.reconnect = Some(BASE.into());
    app.toggle_library();
    assert!(!app.library.open && app.library_save(Some("copy".into()), false).is_err());
    let (tx, rx) = mpsc::channel();
    app.library.pending = Some(Pending {
        owner: String::new(),
        base: BASE.into(),
        tab: None,
        rx,
    });
    app.busy = true;
    tx.send(Ok(Reply::Stars(HashSet::from(["old.json".into()]))))
        .unwrap();
    app.poll_library(&ctx);
    assert!(app.busy && app.library.favorites.is_empty());
}
fn settle(ctx: &Context, app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(12);
    for _ in 0..3 {
        tick(ctx, app, vec![]);
    }
    while app.library.pending.is_some() {
        assert!(Instant::now() < deadline, "等待工作流服务超时");
        std::thread::sleep(Duration::from_millis(8));
        tick(ctx, app, vec![]);
    }
    assert!(!app.busy);
}
fn click(ctx: &Context, app: &mut App, label: &str) {
    settle(ctx, app);
    let p = text_control(ctx, app, label, 0.);
    gesture(ctx, app, p, p);
    settle(ctx, app);
}
#[test]
#[ignore = "通过 scripts/compat/workflow_library.py 在隔离服务运行"]
fn library_server_roundtrip() -> Result<()> {
    let root = PathBuf::from(std::env::var_os("BETTER_CUI_LIBRARY_TEST").context("缺少临时目录")?)
        .canonicalize()?;
    let owner = root.parent().unwrap().parent().unwrap().parent().unwrap();
    ensure!(
        owner.parent() == Some(std::path::Path::new("target").canonicalize()?.as_path())
            && owner
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("workflow-fixture-"),
        "必须由测试脚本启动"
    );
    let original = "视频/镜头 A+#1.json";
    let reference = load(&root.join(original))?;
    ensure!(
        reference == load(std::path::Path::new("examples/gradient.json"))?
            && client::load(BASE, original, &Profile::default())? == reference,
        "测试目录不匹配"
    );
    let ctx = Context::default();
    let mut app = App::new(empty_workflow(), None, BASE.into());
    app.catalog = backend::catalog(BASE)?;
    let expected = prompt::export_graph(&reference, &app.catalog)?;
    // 单用户模式会忽略请求头，不能允许已经选中过其他用户的窗口写到默认目录。
    let stale = Profile {
        id: "studio_a".into(),
        name: "模拟旧用户".into(),
    };
    assert!(client::load(BASE, original, &stale).is_err());
    assert!(client::store(BASE, "模拟误写.json", &reference, None, &stale).is_err());
    assert!(!root.join("模拟误写.json").exists());
    click(&ctx, &mut app, "工作流库");
    assert!(
        app.library.open && app.library.entries.len() >= 13,
        "{}",
        app.status
    );
    assert!(!app.library.entries.iter().any(|e| e.name.ends_with(".txt")));
    click(&ctx, &mut app, "视频");
    click(&ctx, &mut app, "镜头 A+#1");
    assert_eq!(app.tab_count(), 2, "{}", app.status);
    assert!(
        app.remote.as_ref().unwrap().name == original && app.path.is_none() && app.doc == reference
    );
    let id = app.tabs.id();
    app.checkpoint();
    app.edit()["nodes"][0]["pos"][0] = json!(318);
    let edited = app.doc.clone();
    app.activate(0)?;
    app.library_open(original.into())?;
    assert_eq!(app.tabs.id(), id);
    assert!(app.doc == edited && app.saved == reference && app.tab_count() == 2);
    click(&ctx, &mut app, "另存到后端");
    let name = format!("回归/文件 +#{}", uuid::Uuid::new_v4());
    app.library.draft.as_mut().unwrap().1 = name.clone();
    click(&ctx, &mut app, "确认新建");
    let dest = format!("{name}.json");
    assert!(app.library.error.is_empty(), "{}", app.status);
    assert_eq!(load(&root.join(&dest))?, edited);
    assert_eq!(load(&root.join(original))?, reference);
    assert!(app.saved == app.doc && app.remote.as_ref().unwrap().name == dest);
    // 后端成功写入旧快照时，即使 UI 已继续编辑，也不能错误清除 dirty 或关闭标签。
    app.edit()["nodes"][0]["pos"][1] = json!(333);
    let first = app.doc.clone();
    app.library_save(None, true)?;
    app.edit()["nodes"][0]["pos"][1] = json!(777);
    settle(&ctx, &mut app);
    assert!(
        app.tabs.id() == id
            && app.saved == first
            && app.saved != app.doc
            && app.dirty == Some(true),
        "{}",
        app.status
    );
    assert_eq!(client::load(BASE, &dest, &Profile::default())?, first);
    click(&ctx, &mut app, "保存修改");
    let final_doc = app.doc.clone();
    assert_eq!(client::load(BASE, &dest, &Profile::default())?, final_doc);
    assert_eq!(prompt::export_graph(&final_doc, &app.catalog)?, expected);
    // 另一窗口已改动这个合成文件。保存应拒绝覆盖，且继续保留当前文档。
    let mut other = final_doc.clone();
    other["extra"]["outside"] = json!(true);
    save(&other, &root.join(&dest))?;
    app.edit()["extra"]["local"] = json!(true);
    app.save(false);
    settle(&ctx, &mut app);
    assert!(app.status.contains("已被修改") && app.saved == final_doc && app.doc != app.saved);
    assert_eq!(load(&root.join(&dest))?, other);
    let local = tempfile::tempdir()?;
    app.write_document(&local.path().join("本地.json"))?;
    assert!(app.remote.is_none() && app.path.is_some());
    app.library_save(Some(dest.clone()), false)?;
    settle(&ctx, &mut app);
    assert!(
        app.status.contains("同名") && app.remote.is_none(),
        "{}",
        app.status
    );
    app.library_open("损坏.json".into())?;
    settle(&ctx, &mut app);
    assert!(app.tab_count() == 2 && app.path.is_some() && !app.library.error.is_empty());
    app.catalog = V::Null;
    app.library_open("执行图.json".into())?;
    settle(&ctx, &mut app);
    assert!(
        app.tab_count() == 3 && app.remote.is_none() && app.saved.is_null() && app.serial == 0,
        "{}",
        app.status
    );
    assert!(app.catalog.is_object());
    app.library_open(dest)?;
    settle(&ctx, &mut app);
    assert_eq!(app.doc, other);
    app.edit()["extra"]["again"] = json!(true);
    app.library_save(None, true)?;
    settle(&ctx, &mut app);
    assert_eq!(app.tab_count(), 3);
    assert!(app.serial == 0);
    println!(
        "library_real folders=ok encoded_name=ok dedup=ok save_as=ok save=ok conflict=protected late_edit=dirty local_detach=ok duplicate=protected api=ok close=ok submitted=0"
    );
    Ok(())
}

/// 只向临时服务提交与内置示例具有完全相同节点和执行参数的画布。
/// 原版保存可能重排对象键或将 1.0 写作 1，比较执行语义后再核对最终像素。
#[test]
#[ignore = "独立服务和原版另存的合成画布"]
fn library_browser_saved() -> Result<()> {
    let Some(path) = std::env::var_os("BETTER_CUI_LIBRARY_BROWSER") else {
        return Ok(());
    };
    let name = path.to_str().context("无效路径")?;
    ensure!(
        name.starts_with("原版/回读 +#") && client::valid(name),
        "只能打开原版测试副本"
    );
    let ctx = Context::default();
    let mut app = App::new(empty_workflow(), None, BASE.into());
    app.catalog = backend::catalog(BASE)?;
    app.show_workflows(true, false, None)?;
    ensure!(
        app.library.entries.iter().any(|e| e.name == name),
        "目录中没有原版副本"
    );
    app.library_open(name.into())?;
    settle(&ctx, &mut app);
    verify_links(&app.doc)?;
    ensure!(
        app.tab_count() == 2 && app.serial == 0 && app.saved == app.doc && app.remote.is_some(),
        "原版画布未在新页中打开"
    );
    let expected = prompt::compile(&parse(crate::SAMPLE)?, &app.catalog)?;
    let api = prompt::compile(&app.doc, &app.catalog)?;
    fn equivalent(a: &V, b: &V) -> bool {
        match (a, b) {
            (V::Number(n), V::Number(m)) => n.as_f64() == m.as_f64(),
            (V::Object(one), V::Object(two)) => {
                one.len() == two.len()
                    && one
                        .iter()
                        .all(|(k, v)| two.get(k).is_some_and(|value| equivalent(v, value)))
            }
            _ => a == b,
        }
    }
    ensure!(
        api.as_object().unwrap().len() == 6 && expected.as_object().unwrap().len() == 6,
        "非测试工作流"
    );
    for (key, node) in expected.as_object().unwrap() {
        ensure!(
            node["class_type"] == api[key]["class_type"]
                && equivalent(&node["inputs"], &api[key]["inputs"]),
            "#{key} 执行参数不符"
        );
    }
    app.start(true);
    crate::app::tests::wait_for_preview(&ctx, &mut app);
    let output = &app.gallery.nodes["6"][0].original.as_ref().unwrap().path;
    let data = image::load_from_memory(&std::fs::read(output)?)?.to_rgb8();
    let reference = image::open("examples/api/gradient.png")?.to_rgb8();
    ensure!(
        data == reference && data.dimensions() == (768, 512),
        "输出像素不符"
    );
    println!(
        "library_browser_saved files={} loaded=match submitted=1 automatic=0 rgb=match pixels=393216",
        app.library.entries.len()
    );
    Ok(())
}

/// 真实文件只使用本地内存，不启动服务，不将文件名、参数或图片发往测试服务。
#[test]
fn library_local_corpus() -> Result<()> {
    let Some(root) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let mut app = App::new(empty_workflow(), None, String::new());
    let mut cpu = crate::native::Cpu::new();
    let mut count = 0;
    for item in std::fs::read_dir(root)? {
        let path = item?.path();
        if !path.is_file()
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let name = path
            .file_name()
            .unwrap()
            .to_str()
            .context("工作流文件名无效")?
            .to_owned();
        ensure!(client::valid(&name), "真实文件名未通过检查");
        app.library.entries.push(client::Entry {
            name: name.clone(),
            modified: 0,
            size: path.metadata()?.len(),
        });
        let before = load(&path)?;
        app.library_apply(&cpu.ctx, Reply::Open(before.clone(), name, None), false)?;
        count += 1;
        ensure!(
            app.doc == before && app.saved == before,
            "第 {count} 个文档变化"
        );
    }
    app.library.open = true;
    app.library.rebuild();
    ensure!(
        count > 0 && app.library.rows.len() == count,
        "工作流数量异常"
    );
    for i in 0..count {
        let name = app.library.entries[i].name.clone();
        let tab = app.existing_remote("", &name).context("未找到标签")?;
        app.activate(tab)?;
        cpu.snapshot(&mut app, None)?;
        ensure!(
            app.doc == app.saved && app.tab_count() == count + 1 && app.serial == 0,
            "文档发生变化"
        );
    }
    println!("library_local files={count} rendered={count} writes=0 sent=0");
    Ok(())
}

#[test]
fn library_profile_modes_and_late_user() -> Result<()> {
    assert!(client::decode_profiles(&json!({"storage":"server","migrated":false}))?.is_none());
    let empty = client::decode_profiles(&json!({"storage":"server","users":{}}))?;
    assert_eq!(empty, Some(vec![]));
    let profiles=client::decode_profiles(&json!({"storage":"server","users":{"__system":"reserved","alice":"甲","bad\nid":"reject","bob":"乙"}}))?.unwrap();
    assert_eq!(profiles.len(), 2);
    assert!(!client::valid(".index.json") && !client::valid(".INDEX.JSON"));
    let ctx = Context::default();
    let mut app = App::new(empty_workflow(), None, BASE.into());
    app.library.open = true;
    app.library.profile = profiles[0].clone();
    let (tx, rx) = mpsc::channel();
    app.library.pending = Some(Pending {
        base: BASE.into(),
        tab: None,
        owner: profiles[1].id.clone(),
        rx,
    });
    tx.send(Ok(Reply::Stars(HashSet::from(["old.json".into()]))))
        .unwrap();
    app.poll_library(&ctx);
    assert!(app.library.favorites.is_empty() && app.library.pending.is_none());
    Ok(())
}

/// 只在工作流库内容区按完整文案查找。顶部标签也可能叫同一个文件名，
/// 底部状态栏的「工作流收藏已同步」也会命中简单的「收藏」子串匹配。
fn library_control(ctx: &Context, app: &mut App, label: &str) -> egui::Pos2 {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440., 900.),
        )),
        ..Default::default()
    };
    let frame = ctx.run_ui(raw, |ui| app.ui(ui));
    frame
        .shapes
        .iter()
        .find_map(|shape| {
            if let egui::Shape::Text(t) = &shape.shape
                && t.pos.x < 310.
                && (50.0..865.0).contains(&t.pos.y)
                && t.galley.text().trim() == label
            {
                return Some(t.pos + t.galley.size() * 0.5);
            }
            None
        })
        .unwrap_or_else(|| panic!("未找到工作流库控件 {label}"))
}

/// 完整多用户测试只能运行在专用 18192 合成目录中。手动浏览器对照与普通
/// 单用户测试使用不同入口，不能依赖默认用户的工作流恰好和其他用户相同。
#[test]
#[ignore = "由 workflow_library.py --multi 启动"]
fn library_multi_user() -> Result<()> {
    const SERVICE: &str = "http://127.0.0.1:18192";
    let Some(path) = std::env::var_os("BETTER_CUI_LIBRARY_MULTI") else {
        return Ok(());
    };
    let first = PathBuf::from(path).canonicalize()?;
    let owner = first.ancestors().nth(3).context("缺少临时目录")?;
    ensure!(
        owner.parent() == Some(std::path::Path::new("target").canonicalize()?.as_path())
            && owner
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("workflow-fixture-")
            && first == owner.join("user/studio_a/workflows"),
        "非独立测试目录"
    );
    let second = owner.join("user/studio_b/workflows");
    let shared = "渐变示例.json";
    let a = load(&first.join(shared))?;
    let b = load(&second.join(shared))?;
    ensure!(a != b && b["nodes"][0]["pos"][0] == 4242, "缺少隔离样例");
    let ctx = Context::default();
    let mut app = App::new(empty_workflow(), None, SERVICE.into());
    click(&ctx, &mut app, "工作流库");
    assert!(!app.library.ready && app.library.entries.is_empty());
    assert!(app.library_save(Some("未选择".into()), false).is_err());
    click(&ctx, &mut app, "镜头组");
    assert_eq!(app.library.profile.id, "studio_a");
    assert!(app.library.ready && app.library.star_error.is_none());
    let users = app.library.users.clone().unwrap();
    let profile = |id: &str| users.iter().find(|p| p.id == id).unwrap().clone();
    assert!(app.library.favorites.contains("视频/镜头 A+#1.json"));
    assert!(
        !app.library
            .entries
            .iter()
            .any(|e| e.name == "原画专用.json" || e.name == ".index.json")
    );
    // 同一临时服务重复运行时，先恢复本例的初始收藏状态。
    if app.library.favorites.contains(shared) {
        app.profile_action(profiles::Action::Star(shared.into(), false))?;
        settle(&ctx, &mut app);
    }
    for filtered in [true, false] {
        let button = library_control(&ctx, &mut app, "收藏");
        gesture(&ctx, &mut app, button, button);
        settle(&ctx, &mut app);
        assert_eq!(app.library.only_stars, filtered);
        if filtered {
            assert_eq!(app.library.rows.len(), 1);
        }
    }
    // 星标在文件行的右端，点击后应保留当前标签。
    let row = library_control(&ctx, &mut app, "渐变示例");
    let star = egui::pos2(286., row.y);
    gesture(&ctx, &mut app, star, star);
    settle(&ctx, &mut app);
    assert!(
        app.tab_count() == 1 && app.library.favorites.contains(shared),
        "{}",
        app.status
    );
    let idx: V = serde_json::from_slice(&std::fs::read(first.join(".index.json"))?)?;
    assert_eq!(idx["preserve"], json!([1, 2]));
    assert!(list(&idx["favorites"]).contains(&json!("workflows/尚未同步.json")));
    gesture(&ctx, &mut app, row, row);
    settle(&ctx, &mut app);
    assert!(app.doc == a && app.tab_count() == 2);
    let tab = app.tabs.id();
    app.edit()["extra"]["edited"] = json!("a");
    app.edit()["extra"]["iteration"] = json!(uuid::Uuid::new_v4().to_string());
    app.library.query = "old".into();
    app.library.draft = Some((tab, "bad".into()));
    app.profile_action(profiles::Action::Pick(profile("studio_b")))?;
    settle(&ctx, &mut app);
    assert!(app.library.ready && app.library.profile.id == "studio_b");
    assert!(
        app.library.query.is_empty()
            && !app.library.favorites.contains(shared)
            && !app.library.favorites.contains("视频/镜头 A+#1.json")
            && app.library.draft.is_none()
    );
    assert!(
        app.library
            .entries
            .iter()
            .any(|e| e.name == "原画专用.json")
    );
    assert!(app.library_save(None, false).is_err() && app.doc != app.saved);
    let item = library_control(&ctx, &mut app, "渐变示例");
    gesture(&ctx, &mut app, item, item);
    settle(&ctx, &mut app);
    assert!(
        app.doc == b && app.tab_count() == 3 && app.tabs.id() != tab,
        "标签 {} 文档匹配 {} 状态 {}",
        app.tab_count(),
        app.doc == b,
        app.status
    );
    assert_eq!(app.remote.as_ref().unwrap().profile.id, "studio_b");
    app.edit()["extra"]["edited"] = json!("b");
    app.edit()["extra"]["iteration"] = json!(uuid::Uuid::new_v4().to_string());
    app.library.hide();
    app.save(false);
    settle(&ctx, &mut app);
    assert_eq!(load(&second.join(shared))?["extra"]["edited"], "b");
    assert_eq!(load(&first.join(shared))?, a);
    click(&ctx, &mut app, "工作流库");
    assert_eq!(app.library.profile.id, "studio_b");
    app.profile_action(profiles::Action::Star("原画专用.json".into(), true))?;
    settle(&ctx, &mut app);
    assert!(app.library.favorites.contains("原画专用.json"));
    assert_eq!(
        serde_json::from_slice::<V>(&std::fs::read(first.join(".index.json"))?)?,
        idx
    );
    app.profile_action(profiles::Action::Pick(profile("studio_a")))?;
    settle(&ctx, &mut app);
    app.library_open(shared.into())?;
    assert!(app.tabs.id() == tab && app.doc["extra"]["edited"] == "a" && app.tab_count() == 3);
    app.save(false);
    settle(&ctx, &mut app);
    assert_eq!(load(&first.join(shared))?["extra"]["edited"], "a");
    assert_eq!(load(&second.join(shared))?["extra"]["edited"], "b");
    assert!(client::store(SERVICE, shared, &a, None, &Profile::default()).is_err());
    assert!(client::create(SERVICE, "镜头组").is_err());
    click(&ctx, &mut app, "新建用户");
    let nickname = format!("临时组{}", uuid::Uuid::new_v4().simple());
    app.library.creating = Some(nickname.clone());
    click(&ctx, &mut app, "确认创建");
    assert_eq!(app.library.profile.name, nickname, "{}", app.status);
    assert!(
        app.library.ready && app.library.entries.is_empty() && app.library.favorites.is_empty()
    );
    app.library_save(Some("本组副本".into()), false)?;
    settle(&ctx, &mut app);
    let new_dir = owner
        .join("user")
        .join(&app.library.profile.id)
        .join("workflows");
    assert_eq!(load(&new_dir.join("本组副本.json"))?, app.doc);
    std::fs::write(new_dir.join(".index.json"), b"{")?;
    app.library.refresh(SERVICE);
    settle(&ctx, &mut app);
    assert!(app.library.entries.len() == 1 && app.library.star_error.is_some());
    assert!(
        app.profile_action(profiles::Action::Star("本组副本.json".into(), true))
            .is_err()
    );
    assert_eq!(std::fs::read(new_dir.join(".index.json"))?, b"{");
    assert_eq!(app.serial, 0);
    println!(
        "library_multi_user separate_tabs=ok isolated_writes=ok duplicate=protected wrong_user=blocked favorites=isolated missing_index=created corrupt_index=protected created_user=ok submitted=0"
    );
    Ok(())
}

/// 原版浏览器在第二位用户下收藏子目录并取消旧项。用两个用户各自的
/// 目录重新请求，不能复用先前序列化的文件或本地缓存。
#[test]
#[ignore = "先用 workflow_library.py --multi 运行原版收藏操作"]
fn library_browser_profile() -> Result<()> {
    const SERVICE: &str = "http://127.0.0.1:18192";
    let a = client::listing(SERVICE, "studio_a")?;
    let b = client::listing(SERVICE, "studio_b")?;
    let first = a.stars?;
    let second = b.stars?;
    assert!(first.contains("渐变示例.json") && first.contains("视频/镜头 A+#1.json"));
    assert!(second.contains("图像/双层合成.json") && !second.contains("原画专用.json"));
    assert!(!first.contains("图像/双层合成.json") && !second.contains("渐变示例.json"));
    let mut app = App::new(empty_workflow(), None, SERVICE.into());
    app.show_workflows(true, false, Some("studio_b".into()))?;
    app.library.only_stars = true;
    app.library.rebuild();
    let [Row::File(i)] = &app.library.rows[..] else {
        anyhow::bail!("收藏目录缺少唯一条目")
    };
    assert_eq!(app.library.entries[*i].name, "图像/双层合成.json");
    assert!(
        app.show_workflows(true, false, Some("unknown".into()))
            .is_err()
    );
    println!(
        "library_browser_profile users=2 nested=ok removed=ok isolated=ok invalid_id=blocked submitted=0"
    );
    Ok(())
}
