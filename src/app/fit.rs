//! 显式整理命令不移动子项。先在当前画布上算出完整的新边界，确认有效后才写入一次历史。
//! 普通拖动仍受图钉限制，原版这两条命令允许调整固定项且保留其状态。
use super::*;
use crate::layout::grid::Grid;
use egui::{Rect, pos2};

use crate::layout::groups::{contains, group_rect, nested};

impl App {
    /// 新分组只包围当前选区。已有分组每次重算成员，避免移动完节点后使用上次的集合。
    /// 几何分线点按 20×20 的命中框计入，分组只有完全位于另一组内才是其子项。
    pub(super) fn fit_group(&mut self, index: Option<usize>, grid: Grid) -> Result<()> {
        let g = self.g();
        let groups = list(&g["groups"]);
        let frame = index.map(|i| group_rect(&g["groups"][i])).transpose()?;
        let mut bounds = Rect::NOTHING;
        let nodes = list(&g["nodes"]);
        let mut include = |i: usize| -> Result<()> {
            let n = nodes.get(i).context("节点选择已失效")?;
            let rect = self
                .geometry
                .as_ref()
                .and_then(|layout| layout.rects.get(i))
                .copied()
                .unwrap_or_else(|| crate::canvas::bounds(n));
            if frame.is_none_or(|r| contains(r, rect.center())) {
                ensure!(rect.is_finite() && rect.is_positive(), "节点边界无效");
                bounds = bounds.union(rect);
            }
            Ok(())
        };
        if frame.is_some() {
            for i in 0..nodes.len() {
                include(i)?;
            }
        } else {
            for &i in &self.canvas.selected {
                include(i)?;
            }
        }
        for p in crate::routes::geometry_points(g) {
            let [x, y] = pair(&p["pos"]);
            let at = pos2(x, y);
            if frame.map_or_else(
                || {
                    p["id"]
                        .as_u64()
                        .is_some_and(|id| self.canvas.points.contains(&id))
                },
                |r| contains(r, at),
            ) {
                bounds = bounds.union(Rect::from_center_size(at, vec2(20., 20.)));
            }
        }
        if let Some(outer) = frame {
            for child in groups {
                if let Some(rect) = nested(outer, child) {
                    bounds = bounds.union(rect);
                }
            }
        } else {
            for &i in self.canvas.selected_groups() {
                bounds = bounds.union(group_rect(&g["groups"][i])?);
            }
        }
        if bounds == Rect::NOTHING {
            self.status = "没有可包围的节点、分线点或分组".into();
            return Ok(());
        }
        let next = grid.group_bounds(bounds, index.is_some())?;
        if let Some(i) = index {
            if list(&groups[i]["bounding"])[..4].iter().map(num).eq(next) {
                return Ok(());
            }
            self.checkpoint();
            // 保留插件扩展的尾部数据、颜色、标题、ID 和锁定状态。
            let b = &mut self.edit()["groups"][i]["bounding"];
            for (j, value) in next.into_iter().enumerate() {
                b[j] = json!(value);
            }
            self.status = "分组已贴合内容".into();
        } else {
            ensure!(
                g["groups"].is_null() || g["groups"].is_array(),
                "无效分组列表"
            );
            let i = groups.len();
            let last = groups
                .iter()
                .filter_map(|v| v["id"].as_u64())
                .max()
                .unwrap_or(0)
                .max(g["state"]["lastGroupId"].as_u64().unwrap_or(0));
            let id = last.checked_add(1).context("分组 ID 耗尽")?;
            self.checkpoint();
            let g = self.edit();
            if g["state"].is_object() {
                g["state"]["lastGroupId"] = json!(id);
            }
            if g["groups"].is_null() {
                g["groups"] = json!([]);
            }
            g["groups"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":id,"title":"新分组","bounding":next,
                "color":"#5384b0","font_size":21,"flags":{}}));
            self.group_edit = Some((i, "新分组".into()));
        }
        Ok(())
    }

    /// 只写正文尺寸，保留位置与控件。即使选区中最后一项已经失效也不能只改前半批。
    pub(super) fn fit_nodes(&mut self) -> Result<()> {
        let nodes = list(&self.g()["nodes"]);
        let mut changes = Vec::new();
        for &i in &self.canvas.selected {
            let n = nodes
                .get(i)
                .filter(|v| v.is_object())
                .context("节点选择已失效")?;
            let size = crate::canvas::resize::fit_size(n, &self.catalog, subgraphs(&self.doc));
            ensure!(size.into_iter().all(|x| x > 0. && x < 1e8), "无效节点尺寸");
            if pair(&n["size"]) != size {
                changes.push((i, size));
            }
        }
        let count = changes.len();
        if count > 0 {
            self.checkpoint();
            let nodes = &mut self.edit()["nodes"];
            for (i, size) in changes {
                let v = &mut nodes[i]["size"];
                if v.is_array() && list(v).len() > 2 {
                    v[0] = json!(size[0]);
                    v[1] = json!(size[1]);
                } else {
                    set_pair(v, size);
                }
            }
        }
        self.status = format!("适应内容 · 调整了 {count} 个节点");
        Ok(())
    }
}
