//! 从空白处框选连线。只在松手时检查可见路径，平时只查询高亮段序号。
//! 一段共享路径可能对应多条可执行边；悬空线和隐藏分支不参与批量操作。
use super::*;
use crate::route_view::{Mode, Segment};
use crate::routes::Routes;
use anyhow::{Result, ensure};
use std::collections::HashSet;

pub(crate) struct Selection {
    /// 记录完整边，使用前再次核对身份，不能把旧数组位置用于删线。
    pub(crate) edges: Vec<V>,
    highlighted: HashSet<usize>,
    anchor: Pos2,
}

fn path(seg: &Segment, mode: Mode, rect: Rect) -> Vec<Pos2> {
    if mode == Mode::Spline {
        let spline = seg.spline(seg.a, seg.b, 1., 1.);
        if !Rect::from_points(&spline.points).intersects(rect) {
            return vec![];
        }
        // 原版框选在世界坐标中等分 16 段。与单击插点的 6 像素容差相互独立。
        (0..=16).map(|i| spline.sample(i as f32 / 16.)).collect()
    } else if Rect::from_two_pos(seg.a, seg.b)
        .expand(15.)
        .intersects(rect)
    {
        seg.polyline(mode, seg.a, seg.b, 1.)
    } else {
        vec![]
    }
}

impl Selection {
    pub(super) fn collect(g: &V, lines: &Lines, mode: Mode, rect: Rect, x: f32) -> Option<Self> {
        if lines.invalid || !rect.is_finite() {
            return None;
        }
        let links = list(&g["links"]);
        let mut ends = HashSet::new();
        let mut edges = HashSet::new();
        let mut cross = f32::INFINITY;
        let mut top = f32::INFINITY;
        for seg in &lines.segments {
            if seg.piece.edge >= links.len() {
                continue;
            }
            let points = path(seg, mode, rect);
            if !points
                .windows(2)
                .any(|p| links::interval(p[0], p[1], rect).is_some())
            {
                continue;
            }
            if let Some(id) = seg.piece.end {
                ends.insert(id);
            } else {
                edges.insert(seg.piece.edge);
            }
            // 工具条优先跟随松手处的最高交点，松手超出路径时退到框内最高点。
            for p in &points {
                if rect.contains(*p) {
                    top = top.min(p.y);
                }
            }
            for p in points.windows(2) {
                let (a, b) = (p[0], p[1]);
                if x < a.x.min(b.x) || x > a.x.max(b.x) {
                    continue;
                }
                let y = if a.x == b.x {
                    a.y.min(b.y)
                } else {
                    a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x)
                };
                if rect.y_range().contains(y) {
                    cross = cross.min(y);
                }
            }
        }
        if ends.is_empty() && edges.is_empty() {
            return None;
        }
        let routes = Routes::read(g).ok()?;
        let mut selected = vec![];
        let mut prefix = HashSet::new();
        for (edge, l) in links.iter().enumerate() {
            let route = &routes.paths[edge];
            if presentation::get(g, l)["hidden"] != true
                && (edges.contains(&edge) || route.iter().any(|id| ends.contains(id)))
            {
                selected.push(l.clone());
                edges.insert(edge);
                prefix.extend(route.iter().copied());
            }
        }
        if selected.is_empty() {
            return None;
        }
        let highlighted = lines
            .segments
            .iter()
            .enumerate()
            .filter_map(|(i, seg)| {
                seg.piece
                    .end
                    .map_or_else(
                        || edges.contains(&seg.piece.edge),
                        |id| prefix.contains(&id),
                    )
                    .then_some(i)
            })
            .collect();
        let y = if cross.is_finite() {
            cross
        } else if top.is_finite() {
            top
        } else {
            rect.top()
        };
        Some(Self {
            edges: selected,
            highlighted,
            anchor: pos2(x, y),
        })
    }

    pub(super) fn highlights(&self, index: usize) -> bool {
        self.highlighted.contains(&index)
    }

    /// 暂存整次批量操作。任一标签损坏或目标已换线都不提交部分结果。
    pub(crate) fn apply(&self, g: &V, hide: bool) -> Result<V> {
        let current: HashMap<_, _> = list(&g["links"])
            .iter()
            .map(|l| (key(slot(l, 0)), l))
            .collect();
        ensure!(current.len() == list(&g["links"]).len(), "重复的连线编号");
        let mut next = g.clone();
        for l in &self.edges {
            let id = slot(l, 0);
            ensure!(
                current.get(&key(id)) == Some(&l) && presentation::get(g, l)["hidden"] != true,
                "连线已变化，请重新框选"
            );
            if hide {
                presentation::update(&mut next, id, presentation::Change::Hide(true))?;
            } else {
                disconnect(&mut next, id);
            }
        }
        if !hide {
            // 某些原图已有普通输出反向索引残缺。仅在校验副本中修复，交叉核对
            // “先修复再断开”和“先断开再修复”。不把未选中端口的修补写给用户。
            if verify_links(&next).is_err() {
                let (mut expected, old_errors) = repair_outputs(g)?;
                ensure!(old_errors > 0, "断线引入了索引错误");
                for link in &self.edges {
                    disconnect(&mut expected, slot(link, 0));
                }
                let (checked, new_errors) = repair_outputs(&next)?;
                ensure!(
                    old_errors >= new_errors && checked == expected,
                    "断线改变了其他端口的引用"
                );
            }
            Routes::read(&next)?;
        }
        Ok(next)
    }

    pub(super) fn toolbar(
        &self,
        ctx: &egui::Context,
        canvas: &Canvas,
        viewport: Rect,
        actions: &mut Vec<Action>,
    ) {
        let at = canvas.screen(self.anchor);
        if !viewport.contains(at) {
            return;
        }
        egui::Area::new(egui::Id::unique("selected-wires"))
            .order(egui::Order::Foreground)
            .movable(false)
            .constrain_to(viewport)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(at - vec2(0., 12.))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} 条连线", self.edges.len()));
                        if ui.button("隐藏选中线").clicked() {
                            actions.push(Action::HideWires);
                        }
                        if ui
                            .button("断开选中线")
                            .on_hover_text("Delete · 保留节点")
                            .clicked()
                        {
                            actions.push(Action::DeleteWires);
                        }
                    });
                });
            });
    }
}

#[cfg(test)]
impl Geometry {
    /// 选一段离节点和圆点足够远的连线用于本机回放，避免按下时触发控件或端口。
    /// 只取几何位置，期望分支由原文档逐个回读，不向外输出文本或几何。
    pub(crate) fn wire_test_centers(&self, g: &V) -> Vec<Pos2> {
        self.links
            .segments
            .iter()
            .filter(|seg| seg.piece.edge < list(&g["links"]).len())
            .flat_map(|seg| {
                let curve = seg.spline(seg.a, seg.b, 1., 1.);
                [0.5, 0.25, 0.75].map(|t| curve.sample(t))
            })
            .filter(|&pt| {
                self.rects.iter().all(|r| !r.expand(32.).contains(pt))
                    && self.links.marks.iter().all(|m| pt.distance(m.pos) > 55.)
                    && ["inputNode", "outputNode"].iter().all(|name| {
                        boundary_rect(g, name).is_none_or(|r| !r.expand(32.).contains(pt))
                    })
                    && list(&g["groups"]).iter().all(|group| {
                        let b = &group["bounding"];
                        let r = Rect::from_min_size(
                            pos2(num(&b[0]), num(&b[1])),
                            vec2(num(&b[2]), num(&b[3])),
                        );
                        !r.expand(28.).contains(pt) || r.shrink(50.).contains(pt)
                    })
            })
            .take(6)
            .collect()
    }
}
