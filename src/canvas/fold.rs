//! LiteGraph 折叠时用正文小字测量标题，实际画字使用标题字号。
//! 这里按世界坐标计算，避免缩放、DPI 或 egui 的像素取整令接线点漂移。
use std::{collections::HashMap, sync::LazyLock};

type Advances = HashMap<char, (i16, Vec<(char, i16)>)>;

/// scripts/compat/fold_layout.py 用 Canvas2D 获取 Inter 的单字宽度和字距。
/// 只在首次遇到折叠节点时解码。排版数据固定，不缓存任何用户标题。
static ADVANCES: LazyLock<Advances> = LazyLock::new(|| {
    type Row = (char, i16, Vec<(char, i16)>);
    let rows: Vec<Row> = serde_json::from_str(include_str!("fold_metrics.json"))
        .expect("折叠标题度量表必须是字符、字宽和字距的三元组");
    rows.into_iter()
        .map(|(ch, advance, mut pairs)| {
            pairs.sort_unstable_by_key(|pair| pair.0);
            (ch, (advance, pairs))
        })
        .collect()
});

pub(super) fn width(title: &str, expanded: f32) -> f32 {
    if !expanded.is_finite() || expanded <= 0. {
        // 尚未初始化尺寸的旧图沿用 LiteGraph 的 NODE_COLLAPSED_WIDTH。
        return 80.;
    }
    // 两端各留一个标题栏高度，展开宽度是上限。不能把结果回写到节点 size。
    expanded.min(60. + measure(title, 12.))
}

/// 折叠时按正文小字号测量，拖拽最小宽度则用标题字号。两者共享一份字距表。
pub(super) fn measure(title: &str, pixels: f32) -> f32 {
    let mut previous: &[(char, i16)] = &[];
    let mut units = 0_i64;
    for ch in title.chars() {
        // Canvas2D 把这些 ASCII 空白视为空格。组合附标和变体选择符不单独占宽。
        let ch = match ch {
            '\t' | '\n' | '\r' | '\u{c}' => ' ',
            '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200d}' | '\u{fe00}'..='\u{fe0f}' => continue,
            c => c,
        };
        if let Some((advance, next)) = ADVANCES.get(&ch) {
            if let Ok(i) = previous.binary_search_by_key(&ch, |pair| pair.0) {
                units += i64::from(previous[i].1);
            }
            units += i64::from(*advance);
            previous = next;
        } else {
            // 中文及全角标点占一格。未覆盖的后备字体也以一格估算。
            units += 2048;
            previous = &[];
        }
    }
    units as f32 * (pixels / 2048.)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use serde_json::json;

    #[test]
    fn fold_layout_original() -> anyhow::Result<()> {
        let samples: V =
            serde_json::from_str(include_str!("../../scripts/compat/fold_layout.json"))?;
        for row in list(&samples) {
            // 原版测量的是相对于 pos 的两个锚点。负坐标和非整数原点同时覆盖偏移。
            let g = json!({"nodes":[{"id":1,"type":row["type"],"title":row["title"],
                "pos":[-55.5,75.25],"size":[row["width"],120],"flags":{"collapsed":true},
                "inputs":[{"name":"image","link":1}],"outputs":[{"name":"IMAGE","links":[2]}]}]});
            let n = &g["nodes"][0];
            let layout = Geometry::new(&g, &V::Null, &[]);
            assert_eq!(title(n, &V::Null), text(&row["display"]));
            assert_eq!(bounds(n), layout.rects[0]);
            assert_eq!(layout.rects[0].size(), vec2(num(&row["collapsed"]), 30.));
            for (out, field) in [(false, "input"), (true, "output")] {
                let [dx, dy] = pair(&row[field]);
                assert_eq!(
                    layout.socket_position(0, out, 0),
                    Some(pos2(-55.5 + dx, 75.25 + dy))
                );
            }
        }
        Ok(())
    }

    #[test]
    fn fold_layout_sources() {
        let g =
            json!({"nodes":[{"id":1,"type":"custom","flags":{"collapsed":true},"size":[300,130]}]});
        let meta =
            json!({"custom":{"display_name":"动态标题","python_module":"custom_nodes.test"}});
        let defs = [json!({"id":"custom","name":"子图"})];
        assert_eq!(Geometry::new(&g, &meta, &[]).rects[0].width(), 108.);
        assert_eq!(Geometry::new(&g, &meta, &defs).rects[0].width(), 84.);
        assert_eq!(super::width("A", 0.), 80.);
        assert_eq!(super::width("A", f32::NAN), 80.);
    }

    /// 本地巡检只把折叠标题经匿名管道交给断网的空白页。参考端根据原版字体
    /// 返回纯数值，避免把个人工作流、路径或标题放进日志及回归基线。
    #[test]
    #[ignore = "需要本机工作流、原版 Inter 和已安装 Playwright 的 Python"]
    fn fold_layout_local() -> anyhow::Result<()> {
        use std::{
            env,
            process::{Command, Stdio},
        };
        let folder = env::var_os("BETTER_CUI_TEXT_WORKFLOWS").unwrap();
        let catalog = crate::compat::read_catalog(&std::path::PathBuf::from(
            env::var_os("BETTER_CUI_PORT_CATALOG").unwrap(),
        ))?;
        let mut samples = vec![];
        let mut widths = vec![];
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let doc = load(&path)?;
            let defs = subgraphs(&doc);
            for g in std::iter::once(&doc).chain(defs) {
                let layout = Geometry::new(g, &catalog, defs);
                for (i, n) in list(&g["nodes"])
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| collapsed(n))
                {
                    let label = layout.instance_titles.get(&i).map_or_else(
                        || title(n, crate::controls::editor_meta(n, &catalog)),
                        String::as_str,
                    );
                    samples.push(json!([label, crate::board::size(n)[0]]));
                    widths.push(layout.rects[i].width());
                }
            }
        }
        anyhow::ensure!(!samples.is_empty(), "未找到折叠节点");
        let mut child = Command::new(env::var_os("BETTER_CUI_FOLD_PYTHON").unwrap())
            .args(["-B", "-s", "-X", "utf8", "scripts/compat/fold_canvas.py"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        serde_json::to_writer(child.stdin.take().unwrap(), &samples)?;
        let result = child.wait_with_output()?;
        anyhow::ensure!(result.status.success(), "参考端测量失败");
        let reference: Vec<f32> = serde_json::from_slice(&result.stdout)?;
        assert_eq!(widths.len(), reference.len());
        let worst = widths
            .iter()
            .zip(&reference)
            .map(|(w, r)| (w - r).abs())
            .fold(0_f32, f32::max);
        println!("fold_layout_local nodes={} max_delta={worst}", widths.len());
        // 绝对坐标相减可能损失尾数，允许大画布上的单精度误差。
        assert!(worst < 0.01);
        Ok(())
    }
}
