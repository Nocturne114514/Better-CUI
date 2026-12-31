//! 本机历史文件只读检查。日志仅保留计数、目录中的公开类型和错误分类，
//! 不写出路径、工作流、图像、种子、查询和用户正文。
use super::*;
use std::{collections::BTreeMap, fs, path::PathBuf};

#[test]
#[ignore = "需要显式指定 PNG 输出目录和离线节点目录"]
fn png_history_archive() -> Result<()> {
    let dir = std::env::var_os("BETTER_CUI_PNG_HISTORY").context("缺少 PNG 目录")?;
    let file = std::env::var_os("BETTER_CUI_IMPORT_CATALOG").context("缺少离线目录")?;
    let catalog = crate::compat::read_catalog(std::path::Path::new(&file))?;
    let mut paths = vec![PathBuf::from(dir)];
    let (mut scanned, mut apis, mut restored, mut paired, mut nodes, mut links) =
        (0, 0, 0, 0, 0, 0);
    let mut errors = BTreeMap::new();
    let (mut invalid_canvas, mut placeholders, mut show, mut uploads) = (0, 0, 0, 0);
    let mut cpu = crate::native::Cpu::new();
    let mut targets = BTreeMap::new();
    while let Some(dir) = paths.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_dir() {
                paths.push(path);
                continue;
            }
            if !ty.is_file()
                || !path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
            {
                continue;
            }
            scanned += 1;
            let api = match read_png_prompt(&path) {
                Ok(api) => api,
                Err(e) if e.is::<NoGraph>() => continue,
                Err(_) => {
                    *errors.entry("invalid_png".into()).or_insert(0usize) += 1;
                    continue;
                }
            };
            apis += 1;
            // 部分第三方文件的 workflow 只是描述信息。默认打开必须拒绝它，
            // 显式的执行图读取应继续独立验证，计数单列，不能算作成功恢复画布。
            let doc = match read_data(&path) {
                Ok(doc) => doc,
                Err(_) => {
                    invalid_canvas += 1;
                    V::Null
                }
            };
            let dual = !doc.is_null() && !is_api(&doc);
            paired += usize::from(dual);
            let result = restore(&api, &catalog);
            for (id, item) in api.as_object().unwrap() {
                let class = text(&item["class_type"]);
                if !matches!(
                    class,
                    crate::multiline::JSON_PAGE | crate::h3::MANIFEST | crate::board::CLASS
                ) {
                    continue;
                }
                let stats = targets.entry(class.to_owned()).or_insert([0usize; 6]);
                stats[0] += 1;
                if let Some((i, node)) = list(&doc["nodes"])
                    .iter()
                    .enumerate()
                    .find(|(_, n)| key(&n["id"]) == *id && n["type"] == class)
                {
                    stats[1] += 1;
                    let editable = match class {
                        crate::multiline::JSON_PAGE => crate::multiline::json_page(node),
                        crate::h3::MANIFEST => crate::saved_widgets::offline(node).is_some(),
                        _ => crate::board::conversion::plan(&doc, i, &catalog[class]).is_ok(),
                    };
                    stats[2] += usize::from(editable);
                    stats[3] += usize::from(
                        class == crate::board::CLASS
                            && node["widgets_values"][0] != item["inputs"]["random_mode"],
                    );
                }
                if let Ok(graph) = &result {
                    stats[4] += 1;
                    let n = list(&graph["nodes"])
                        .iter()
                        .find(|n| key(&n["id"]) == *id && n["type"] == class)
                        .context("目标节点缺失")?;
                    let all =
                        item["inputs"].as_object().unwrap().iter().all(|(k, v)| {
                            v.is_array() || n["widgets_values_named"].get(k) == Some(v)
                        });
                    let editable = match class {
                        crate::multiline::JSON_PAGE => crate::multiline::json_page(n),
                        crate::h3::MANIFEST => crate::saved_widgets::offline(n).is_some(),
                        _ => crate::board::names(n).is_some(),
                    };
                    stats[5] += usize::from(all && editable);
                }
            }
            match result {
                Ok(graph) => {
                    verify_links(&graph)?;
                    ensure!(
                        list(&graph["nodes"]).len() == api.as_object().unwrap().len(),
                        "节点丢失"
                    );
                    nodes += list(&graph["nodes"]).len();
                    links += list(&graph["links"]).len();
                    for n in list(&graph["nodes"]) {
                        placeholders +=
                            usize::from(n["properties"]["better_cui_api_placeholder"] == true);
                        show += usize::from(
                            n["type"] == crate::extensions::SHOW
                                && n["widgets_values"][0].is_array(),
                        );
                        uploads += usize::from(
                            n["type"] == "LoadImage" && n["widgets_values"][1] == "image",
                        );
                    }
                    let mut app = crate::app::App::new(graph, None, String::new());
                    cpu.snapshot(&mut app, None)?;
                    restored += 1;
                }
                Err(e) => {
                    let label = e.to_string();
                    let kind = catalog
                        .as_object()
                        .unwrap()
                        .keys()
                        .filter(|class| label.contains(&format!(" {class}")))
                        .max_by_key(|class| class.len())
                        .cloned()
                        .unwrap_or_else(|| "other".into());
                    *errors.entry(kind).or_default() += 1;
                }
            }
        }
    }
    println!(
        "archive_png files={scanned} api={apis} paired={paired} invalid_canvas={invalid_canvas} restored_rendered={restored} nodes={nodes} links={links} placeholders={placeholders} show={show} uploads={uploads} submitted=0 written=0"
    );
    println!(
        "archive_target counts=[api,paired,editable_or_convertible,conflict,graph_restored,form_matches] {targets:?}"
    );
    println!("archive_errors {errors:?}");
    ensure!(
        targets.values().all(|s| s[4] == s[5]),
        "执行参数未能恢复到编辑器"
    );
    ensure!(apis > 0 && errors.is_empty(), "部分执行图未能恢复");
    Ok(())
}
