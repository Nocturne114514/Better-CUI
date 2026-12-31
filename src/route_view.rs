//! 分线点的世界坐标与切向量随布局一起缓存。绘制和拾取共用相同的控制点，
//! 仅在按下修饰键或右键时对候选曲线做细分，避免大图每帧多一次遍历。
use crate::{
    graph::*,
    routes::{Piece, Routes},
};
use egui::{Color32 as C, Pos2, Rect, Vec2, epaint::CubicBezierShape, vec2};
use serde_json::Value as V;
use std::collections::{HashMap, HashSet};

/// 原版分线点和手柄的所有尺寸都在画布坐标中。偏移量包含圆点半径、
/// 手柄半径和 0.33 倍手柄半径的间距，不能再加固定屏幕像素。
pub const POINT_RADIUS: f32 = 10.;
pub const SLOT_RADIUS: f32 = 5.;
pub const SLOT_OFFSET: f32 = POINT_RADIUS + 1.33 * SLOT_RADIUS;

/// 默认样条的端口控制柄是端点间距的四分之一。保持在同一坐标系计算，
/// 避免近距离、高缩放或超长连线的拾取曲线与绘制曲线分离。
pub fn port_offset(a: Pos2, b: Pos2) -> Vec2 {
    vec2(a.distance(b) * 0.25, 0.)
}

/// 普通分线点有独立的入、出控制柄。方向使用原版各下游角度的均值，
/// 长度则由相邻线段分别确定，不能把很短的入线长度用于所有下游。
#[derive(Clone, Copy, Default)]
struct Junction {
    sum: f32,
    count: usize,
}

impl Junction {
    fn add(&mut self, delta: Vec2) {
        self.sum += delta.angle();
        self.count += 1;
    }

    fn direction(&self, incoming: Vec2) -> Vec2 {
        if self.count == 0 {
            return Vec2::ZERO;
        }
        let angle = incoming.angle();
        let mut half = (angle - self.sum / self.count as f32) * 0.5;
        // 跨越 ±π 时取短弧的角平分线。
        if half.abs() > std::f32::consts::FRAC_PI_2 {
            half += std::f32::consts::PI;
        }
        Vec2::angled(angle - half)
    }
}

/// 仅限制分线点侧的切线长度。末端悬空时方向为零，控制点与圆心重合。
fn controls(a: Pos2, b: Pos2, start: Option<Vec2>, end: Option<Vec2>) -> [Vec2; 2] {
    let horizontal = port_offset(a, b);
    let length = horizontal.x.min(20.);
    [
        start.map_or(horizontal, |dir| dir * length),
        end.map_or(horizontal, |dir| dir * length),
    ]
}

pub struct Mark {
    /// 末端的拖动手柄单独命中，中心圆点仍可移动或框选。
    pub resume: Option<crate::relink::LinkStart>,
    // 圆心按原文档顺序拾取；侧边手柄按可见绘制顺序拾取。不能共用反向遍历。
    pub document_order: usize,
    pub branches: usize,
    /// 根点接回原输出是空操作。非根点即使接回同一输出，也要断开前缀。
    pub root: bool,
    pub id: u64,
    pub piece: Piece,
    pub pos: Pos2,
    pub color: C,
}
impl Mark {
    /// 已接通点有左右两个方向。单独的悬空末端只保留其可续接的一侧，
    /// 悬空路径上的中间点不携带真实边，不能当作普通分支使用。
    pub fn handles(&self) -> impl Iterator<Item = crate::relink::LinkStart> {
        use crate::relink::LinkStart;
        let (right, left) = if self.branches > 0 {
            (
                Some(LinkStart::Branch(self.piece, true)),
                Some(LinkStart::Upstream(self.id)),
            )
        } else {
            (self.resume, None)
        };
        right.into_iter().chain(left)
    }
}

/// 手柄只有在指针靠近时才出现。中心圆点与手柄热区重叠的部分归圆点，
/// 这样不同倍率下移动分线点和继续接线不会互相切换。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    Hidden,
    Outline,
    Active,
}

pub fn slot_state(delta: Vec2, left: bool) -> SlotState {
    let x = if left { -delta.x } else { delta.x };
    if x.abs() > 2. * SLOT_OFFSET || delta.y.abs() > 2. * POINT_RADIUS {
        return SlotState::Hidden;
    }
    if delta.length_sq() <= POINT_RADIUS * POINT_RADIUS {
        return SlotState::Outline;
    }
    let d = vec2(x - SLOT_OFFSET, delta.y).length_sq();
    if d <= (2. * SLOT_RADIUS).powi(2) {
        SlotState::Active
    } else if d <= (5. * SLOT_RADIUS).powi(2) {
        SlotState::Outline
    } else {
        SlotState::Hidden
    }
}

/// LiteGraph 的 Straight 是直角折线，Linear 在两个水平短段之间用直线连接。
/// 可见性单独保存在画布设置里，隐藏后恢复时仍使用上次选择的路径。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Spline,
    Linear,
    Straight,
}

impl Mode {
    /// 端口向外延伸，分线点在原版中方向为 CENTER，没有水平短段。
    /// 先在世界单位确定端口留白，再乘当前倍率。即使反向接线也不交换端点。
    pub(crate) fn polyline(
        self,
        a: Pos2,
        b: Pos2,
        z: f32,
        start_socket: bool,
        end_socket: bool,
    ) -> Vec<Pos2> {
        let d = vec2(
            z * match self {
                Self::Linear => 15.,
                Self::Straight => 10.,
                Self::Spline => unreachable!("曲线使用贝塞尔控制柄"),
            },
            0.,
        );
        let left = if start_socket { a + d } else { a };
        let right = if end_socket { b - d } else { b };
        let mut path = Vec::with_capacity(6);
        path.extend([a, left]);
        if self == Self::Straight {
            let x = (left.x + right.x) * 0.5;
            path.extend([Pos2::new(x, left.y), Pos2::new(x, right.y)]);
        }
        path.extend([right, b]);
        // 连续重复的点会让光栅器算出零长切线，尤其在水平和分线段上。
        path.dedup();
        path
    }
}

pub struct Segment {
    /// 重合点也可能属于不同路径，临时修正切线必须按 ID 区分。
    start_id: Option<u64>,
    /// Shift 迁移整组分支时，共用的首段随指针移动一次。
    pub first: bool,
    pub piece: Piece,
    pub color: C,
    pub a: Pos2,
    pub b: Pos2,
    pub handles: Option<[Vec2; 2]>,
}

impl Segment {
    pub fn spline(&self, a: Pos2, b: Pos2, z: f32, width: f32) -> CubicBezierShape {
        let [start, end] = self.handles.map(|v| v.map(|d| d * z)).unwrap_or_else(|| {
            let d = port_offset(a, b);
            [d, d]
        });
        CubicBezierShape::from_points_stroke(
            [a, a + start, b - end, b],
            false,
            C::TRANSPARENT,
            (width, self.color),
        )
    }

    /// 折线绘制与拾取必须共用同一个路径，避免用户在不可见的旧曲线上插点。
    pub fn polyline(&self, mode: Mode, a: Pos2, b: Pos2, z: f32) -> Vec<Pos2> {
        mode.polyline(a, b, z, self.first, self.piece.end.is_none())
    }

    /// 用屏幕上的逻辑点作容差，缩远后仍可点中细线。端点或控制柄在视口外时也要检查。
    pub fn hit(&self, mode: Mode, a: Pos2, b: Pos2, z: f32, cursor: Pos2) -> bool {
        let points = if mode == Mode::Spline {
            let spline = self.spline(a, b, z, 1.);
            let hull = Rect::from_points(&spline.points);
            if !hull.expand(6.).contains(cursor) {
                return false;
            }
            if hull.size().max_elem() >= 250. {
                return crate::canvas::spline::hit(spline.points, cursor);
            }
            spline.flatten(Some(0.4))
        } else {
            if !Rect::from_two_pos(a, b)
                .expand(15. * z + 6.)
                .contains(cursor)
            {
                return false;
            }
            self.polyline(mode, a, b, z)
        };
        points
            .windows(2)
            .any(|p| crate::canvas::links::near(p[0], p[1], cursor))
    }
}

/// 单线隐藏只替换显示方式，保留分线位置供悬停时从两个标签外缘回显。
pub struct Badge {
    pub edge: usize,
    pub ports: [Pos2; 2],
    bends: Vec<Bend>,
    pub label: String,
    pub color: C,
}

/// 布局只缓存静态拓扑。文字测量、避让完成后才知道标签的实际起点，
/// 因此不能在构图时就把第一处分线的切线按端口位置固化。
struct Bend {
    id: u64,
    pos: Pos2,
    junction: Junction,
    shared: bool,
    earlier: bool,
}

struct RootTangent {
    id: u64,
    direction: Vec2,
    incoming: Vec2,
}

/// 悬停不写入 Lines，也不将临时线段放入插点、删除、框选的命中集合。
#[derive(Default)]
pub(crate) struct Reveal {
    pub segments: Vec<Segment>,
    pub dots: Vec<(u64, Pos2, C)>,
    root: Option<RootTangent>,
}

impl Reveal {
    /// 与原版一样，同一帧最早访问公共根点的输入决定该点切线。
    /// 若标签分支在前，可见分支进入根点的控制柄及离开方向也要随之更新。
    pub fn spline(&self, seg: &Segment, a: Pos2, b: Pos2, z: f32, width: f32) -> CubicBezierShape {
        let mut shape = seg.spline(a, b, z, width);
        if let Some(root) = &self.root {
            if seg.piece.end == Some(root.id) {
                shape.points[2] = b - root.incoming * z;
            }
            if seg.start_id == Some(root.id) {
                shape.points[1] = a + root.direction * (seg.a.distance(seg.b) * 0.25).min(20.) * z;
            }
        }
        shape
    }
}

impl Badge {
    /// 起止点取标签外沿。拐点的下游角度仍来自真实接线，包含隐藏的兄弟分支。
    /// 公共根点允许来自标签的独立入线，其后已显示的共享段不能重复加深。
    pub(crate) fn reveal(&self, start: Pos2, end: Pos2) -> Reveal {
        let mut result = Reveal::default();
        let mut a = start;
        let mut previous = None;
        let mut start_id = None;
        for bend in self.bends.iter().map(Some).chain([None]) {
            let first = start_id.is_none();
            let b = bend.map_or(end, |v| v.pos);
            let origin = if first && bend.is_some_and(|v| v.earlier) {
                self.ports[0]
            } else {
                a
            };
            let next = bend.map(|v| v.junction.direction(b - origin));
            let mut handles = controls(a, b, previous, next);
            if let (Some(v), Some(direction)) = (bend, next) {
                if !v.shared {
                    result.dots.push((v.id, b, self.color));
                }
                if first && v.shared {
                    // 第一段的出柄按标签计算；入柄长度由首次抵达此点的分支决定。
                    handles[1] = direction * (origin.distance(b) * 0.25).min(20.);
                    if !v.earlier {
                        result.root = Some(RootTangent {
                            id: v.id,
                            direction,
                            incoming: handles[1],
                        });
                    }
                }
            }
            let piece = Piece {
                edge: self.edge,
                end: bend.map(|v| v.id),
            };
            if first || !bend.is_some_and(|v| v.shared) {
                result.segments.push(Segment {
                    start_id,
                    first,
                    piece,
                    a,
                    b,
                    color: self.color,
                    handles: Some(handles),
                });
            }
            previous = next;
            start_id = piece.end;
            a = b;
        }
        result
    }
}

#[derive(Default)]
pub struct Lines {
    pub segments: Vec<Segment>,
    pub badges: Vec<Badge>,
    pub marks: Vec<Mark>,
    pub invalid: bool,
}

impl Lines {
    pub fn build(
        g: &V,
        endpoints: &[Option<(Pos2, Pos2, C)>],
        socket: impl Fn(&V, bool, usize) -> Option<(Pos2, C)>,
    ) -> Self {
        let mut out = Self::default();
        let routes = if crate::routes::present(g) {
            match Routes::read(g) {
                Ok(routes) => routes,
                Err(_) => {
                    out.invalid = true;
                    Routes::default()
                }
            }
        } else {
            Routes::default()
        };
        let positions: HashMap<u64, Pos2> = routes
            .points
            .iter()
            .map(|p| (p["id"].as_u64().unwrap(), pair(&p["pos"]).into()))
            .collect();
        // 先收集每条普通边和悬空边对公共点方向的贡献。单独的悬空末端
        // 没有下游方向。原版从输入线头的根点起画，经过路径末点后才到输入端口。
        // 固定端的坐标只查询一次，后面的曲线和鼠标命中都使用这份结果。
        let fixed: Vec<_> = routes
            .floating
            .iter()
            .map(|f| {
                let k = if f.out() { 2 } else { 4 };
                socket(f.owner(), f.out(), slot(&f.link, k).as_u64()? as usize)
            })
            .collect();
        let mut junctions: HashMap<u64, Junction> = HashMap::new();
        let mut collect = |path: &[u64], end: Option<Pos2>| {
            for (i, &id) in path.iter().enumerate() {
                let j = junctions.entry(id).or_default();
                if let Some(next) = path.get(i + 1).map(|n| positions[n]).or(end) {
                    j.add(next - positions[&id]);
                }
            }
        };
        for (edge, path) in routes.paths.iter().enumerate() {
            if let Some((_, b, _)) = endpoints[edge] {
                collect(path, Some(b));
            }
        }
        for (f, anchor) in routes.floating.iter().zip(&fixed) {
            if let Some((port, _)) = anchor {
                collect(&f.path, (!f.out()).then_some(*port));
            }
        }
        let direction = |id: u64, prev: Pos2| junctions[&id].direction(positions[&id] - prev);
        let order: HashMap<_, _> = routes
            .points
            .iter()
            .enumerate()
            .map(|(i, p)| (p["id"].as_u64().unwrap(), (i, list(&p["linkIds"]).len())))
            .collect();
        let mut drawn = HashSet::new();
        for (edge, entry) in endpoints.iter().enumerate() {
            let Some((mut a, b, color)) = *entry else {
                continue;
            };
            let path = routes.paths.get(edge).map(Vec::as_slice).unwrap_or(&[]);
            let link = &g["links"][edge];
            let data = presentation::get(g, link);
            if data["hidden"] == true {
                let label = text(&data["label"]).trim();
                let label = if label.is_empty() {
                    text(slot(link, 5))
                } else {
                    label
                };
                out.badges.push(Badge {
                    edge,
                    ports: [a, b],
                    bends: path
                        .iter()
                        .map(|&id| Bend {
                            id,
                            pos: positions[&id],
                            junction: junctions[&id],
                            shared: false,
                            earlier: false,
                        })
                        .collect(),
                    label: if label.is_empty() {
                        "*".into()
                    } else {
                        // 画布仅排一行，保留文档中的完整原文。
                        label
                            .chars()
                            .take(96)
                            .map(|c| if c.is_control() { ' ' } else { c })
                            .collect()
                    },
                    color,
                });
                // 不占用 drawn，后面仍可见的分支必须能画出公共前缀和手柄。
                continue;
            }
            let mut previous = None;
            let mut id_before = None;
            for end in path.iter().copied().map(Some).chain([None]) {
                let target = end.map_or(b, |id| positions[&id]);
                let piece = Piece { edge, end };
                let next = end.map(|id| direction(id, a));
                if end.is_none_or(|id| drawn.insert(id)) {
                    if let Some(id) = end {
                        out.marks.push(Mark {
                            resume: None,
                            document_order: order[&id].0,
                            branches: order[&id].1,
                            root: previous.is_none(),
                            id,
                            piece,
                            pos: target,
                            color,
                        });
                    }
                    let handles = (!path.is_empty()).then(|| controls(a, target, previous, next));
                    out.segments.push(Segment {
                        start_id: id_before,
                        first: previous.is_none(),
                        piece,
                        color,
                        a,
                        b: target,
                        handles,
                    });
                }
                previous = next;
                id_before = end;
                a = target;
            }
        }
        // 虚拟序号仅用于命中和插点。悬空路径没有第二个节点，不能把它塞进
        // 普通 links 表。重复的公共段由上面的已接通连线优先绘制。
        for (i, f) in routes.floating.iter().enumerate() {
            let Ok(start) = f.start(g) else {
                out.invalid = true;
                continue;
            };
            let Some((port, color)) = fixed[i] else {
                out.invalid = true;
                continue;
            };
            let mut from = port;
            let edge = endpoints.len() + i;
            let wire = color.gamma_multiply(0.33);
            let mut previous = None;
            let mut id_before = None;
            for &id in &f.path {
                let to = positions[&id];
                let root = !f.out() && previous.is_none();
                let next = if root {
                    Vec2::ZERO
                } else {
                    direction(id, from)
                };
                let piece = Piece {
                    edge,
                    end: Some(id),
                };
                let terminal = f.path.last() == Some(&id);
                if drawn.insert(id) {
                    out.marks.push(Mark {
                        id,
                        piece,
                        pos: to,
                        color,
                        resume: terminal.then_some(start),
                        document_order: order[&id].0,
                        branches: 0,
                        root: f.path.first() == Some(&id),
                    });
                    // 只淡化未接通的段。若公共前缀已在上面生成，不再覆盖其亮度。
                    if !root {
                        out.segments.push(Segment {
                            start_id: id_before,
                            // 只有从输出开始的悬空线拥有起点端口，输入侧从分线点起画。
                            first: previous.is_none() && f.out(),
                            piece,
                            a: from,
                            b: to,
                            color: wire,
                            handles: Some(controls(from, to, previous, Some(next))),
                        });
                    }
                } else if terminal && let Some(mark) = out.marks.iter_mut().find(|m| m.id == id) {
                    mark.resume = Some(start);
                }
                previous = Some(next);
                id_before = Some(id);
                from = to;
            }
            if !f.out() {
                // 输入最后一段的控制柄始终位于端口左边。end=None 让 Alt 在
                // 末点与端口之间插入拐点，且不触碰文档中已有点的先后关系。
                out.segments.push(Segment {
                    start_id: id_before,
                    first: false,
                    piece: Piece { edge, end: None },
                    a: from,
                    b: port,
                    color: wire,
                    handles: Some(controls(from, port, previous, None)),
                });
            }
        }
        if out.badges.iter().any(|b| !b.bends.is_empty()) {
            // 原版逐节点、逐输入绘制。边 ID 和保存顺序均不能替代输入遍历顺序。
            let nodes: HashMap<_, _> = list(&g["nodes"])
                .iter()
                .enumerate()
                .map(|(i, n)| (key(&n["id"]), i))
                .collect();
            let rank = |edge: usize| {
                let link = &g["links"][edge];
                (
                    nodes
                        .get(&key(slot(link, 3)))
                        .copied()
                        .unwrap_or(usize::MAX),
                    slot(link, 4).as_u64().unwrap_or(u64::MAX),
                    edge,
                )
            };
            let mut owners = HashMap::new();
            for (edge, path) in routes.paths.iter().enumerate() {
                if let Some(&root) = path.first()
                    && endpoints[edge].is_some()
                    && presentation::get(g, &g["links"][edge])["hidden"] != true
                {
                    let priority = rank(edge);
                    let first = owners.entry(root).or_insert(priority);
                    *first = (*first).min(priority);
                }
            }
            for badge in &mut out.badges {
                let priority = rank(badge.edge);
                for bend in &mut badge.bends {
                    bend.shared = drawn.contains(&bend.id);
                    bend.earlier = owners.get(&bend.id).is_some_and(|&r| r < priority);
                }
            }
        }
        // 与原版可见点集合保持相同的稳定排序。同样多的下游按首次出现
        // 的连线顺序处理，未连接末端排在普通分线点前面。
        out.marks.sort_by_key(|m| m.branches);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    /// 输入侧有多个拐点时，命中前段只在两点之间插入，命中末段才追加。
    /// 不能因路径在接通后会反转，就让编辑中的鼠标落点跳到另一段。
    #[test]
    fn stacked_input_piece_order() -> anyhow::Result<()> {
        let g = parse(include_str!("../examples/floating-input.json"))?;
        let ends = vec![None; list(&g["links"]).len()];
        let lines = Lines::build(&g, &ends, |_, out, _| {
            Some((
                if out {
                    pos2(221., 14.)
                } else {
                    pos2(630., 174.)
                },
                C::WHITE,
            ))
        });
        let parts: Vec<_> = lines
            .segments
            .iter()
            .filter(|s| s.piece.edge == ends.len() + 1)
            .collect();
        assert_eq!(parts.len(), 2);
        for (i, seg) in parts.iter().enumerate() {
            let (updated, id) = crate::routes::insert(&g, None, seg.piece, seg.a.lerp(seg.b, 0.5))?;
            let paths = Routes::read(&updated)?;
            assert_eq!(
                paths.floating[1].path,
                if i == 0 {
                    vec![3, id, 4]
                } else {
                    vec![3, 4, id]
                }
            );
            assert_eq!(paths.floating[0].path, [1, 2]);
            assert!(updated["links"] == g["links"]);
        }
        Ok(())
    }

    /// 必须从真实工作流排版取得端点。直接填入浏览器测得的端口位置会让
    /// 整条曲线在画布上发生平移时，这里的控制点和拾取测试依然错误通过。
    fn canvas_geometry(g: &V) -> Lines {
        crate::canvas::Geometry::new(g, &V::Null, &[]).into_lines()
    }

    /// 标签矩形来自原版 fillText，曲线来自原版真实鼠标悬停的 drawLink。
    /// 只以矩形为输入，不能从期望曲线反推转向或哪些段需要省略。
    #[test]
    fn badge_reveal_browser_geometry() -> anyhow::Result<()> {
        let reference: V =
            serde_json::from_str(include_str!("../scripts/compat/badge-reveal.json"))?;
        let mut total = 0;
        let mut max_error = 0f32;
        for (name, edge) in [
            ("base", 2),
            ("branch", 6),
            ("direct", 3),
            ("shared", 6),
            ("first", 2),
            ("deep", 6),
        ] {
            let mut graph = parse(include_str!("../examples/link-badges.json"))?;
            let item = &reference[name];
            if matches!(name, "shared" | "first" | "deep") {
                graph["extra"]["linkPresentation"]
                    .as_object_mut()
                    .unwrap()
                    .remove(if name == "first" { "6" } else { "2" });
            }
            if name == "deep" {
                let points = graph["extra"]["reroutes"].as_array_mut().unwrap();
                for p in points.iter_mut() {
                    if p["id"] == 2 || p["id"] == 3 {
                        p["parentId"] = serde_json::json!(7);
                    }
                }
                points
                    .push(serde_json::json!({"id":7,"pos":[372,100],"parentId":1,"linkIds":[2,6]}));
            }
            let lines = canvas_geometry(&graph);
            assert!(!lines.invalid);
            let badge = lines
                .badges
                .iter()
                .find(|b| graph["links"][b.edge][0] == edge)
                .unwrap();
            let rects: [[f32; 3]; 2] = serde_json::from_value(item["rects"].clone())?;
            let reveal = badge.reveal(
                pos2(rects[0][0] + rects[0][2], rects[0][1]),
                pos2(rects[1][0], rects[1][1]),
            );
            let mut ids: Vec<_> = lines.marks.iter().map(|m| m.id).collect();
            ids.sort_unstable();
            assert_eq!(serde_json::json!(ids), item["after"]);
            ids.extend(reveal.dots.iter().map(|d| d.0));
            ids.sort_unstable();
            assert_eq!(serde_json::json!(ids), item["marks"]);
            let paths: Vec<[[f32; 2]; 4]> = serde_json::from_value(item["paths"].clone())?;
            assert_eq!(reveal.segments.len(), paths.len(), "{name}");
            for (seg, expected) in reveal.segments.iter().zip(&paths) {
                for z in [0.55, 0.85, 1.35] {
                    let actual = seg.spline(seg.a * z, seg.b * z, z, 3. * z);
                    for (pos, want) in actual.points.iter().zip(expected) {
                        let error = pos.distance(Pos2::from(*want) * z);
                        max_error = max_error.max(error);
                        assert!(
                            error < 0.001,
                            "{name} error={error} actual={pos:?} expected={want:?} scale={z}"
                        );
                    }
                    total += 1;
                }
            }
            // 根点共享时，即使原版先走被隐藏的一条分支，另一条也必须使用同一入柄。
            if matches!(name, "shared" | "first" | "deep") {
                let common = lines
                    .segments
                    .iter()
                    .find(|v| v.piece.end == Some(1))
                    .unwrap();
                let shape = reveal.spline(common, common.a, common.b, 1., 3.);
                assert!(shape.points[2].distance(Pos2::from(paths[0][2])) < 0.001);
            }
        }
        println!(
            "badge_reveal_geometry scenes=6 scaled_segments={total} markers=match max_error={max_error:.6}"
        );
        Ok(())
    }

    /// 控制点和不透明度只从独立采集的参考文件读取，不能反向用于构造 Rust 的曲线。
    #[test]
    fn stacked_curves_match_browser() -> anyhow::Result<()> {
        type Curve = (u64, f32, [[f32; 2]; 4]);
        let reference: HashMap<String, Vec<Curve>> =
            serde_json::from_str(include_str!("../scripts/compat/stacked-curves.json"))?;
        type Polyline = (u64, Vec<[f32; 2]>);
        let modes: HashMap<String, HashMap<String, Vec<Polyline>>> =
            serde_json::from_str(include_str!("../scripts/compat/wire-modes.json"))?;
        let mut total = 0;
        let mut picks = 0;
        for (name, source) in [
            ("floating", include_str!("../examples/floating.json")),
            (
                "floating-input",
                include_str!("../examples/floating-input.json"),
            ),
            (
                "stacked-reroutes",
                include_str!("../examples/stacked-reroutes.json"),
            ),
        ] {
            let g = parse(source)?;
            let lines = canvas_geometry(&g);
            let edge_count = list(&g["links"]).len();
            assert!(!lines.invalid);
            assert_eq!(lines.segments.len(), reference[name].len());
            let trace = &modes[name];
            assert!(trace["HIDDEN"].is_empty());
            for (j, (seg, (id, opacity, expected))) in
                lines.segments.iter().zip(&reference[name]).enumerate()
            {
                let edge = seg.piece.edge;
                let original = if edge < edge_count {
                    &g["links"][edge][0]
                } else {
                    &g["floatingLinks"][edge - edge_count]["id"]
                };
                assert_eq!(original.as_u64(), Some(*id));
                assert!((seg.color.a() as f32 / 255. - opacity).abs() < 0.002);
                for scale in [0.55, 1., 1.5] {
                    let a = seg.a * scale;
                    let b = seg.b * scale;
                    // 两类折线由原版浏览器独立捕获。逐段对比拐点与拾取，
                    // 不能只比起终点或只测中间最长的部分。
                    for (label, mode) in [("LINEAR", Mode::Linear), ("STRAIGHT", Mode::Straight)] {
                        let (edge, path) = &trace[label][j];
                        assert_eq!(id, edge);
                        let actual = seg.polyline(mode, a, b, scale);
                        assert_eq!(actual.len(), path.len(), "{name} {label} {id}");
                        for (p, q) in actual.iter().zip(path) {
                            assert!(
                                p.distance(Pos2::from(*q) * scale) < 0.001,
                                "{name} {label} {id}"
                            );
                        }
                        for line in path.windows(2) {
                            let pt = Pos2::from(line[0]).lerp(Pos2::from(line[1]), 0.5) * scale;
                            assert!(seg.hit(mode, a, b, scale, pt));
                            picks += 1;
                        }
                    }
                    let controls = seg.spline(a, b, scale, 3. * scale).points;
                    for (actual, p) in controls.iter().zip(expected) {
                        assert!(
                            actual.distance(Pos2::from(*p) * scale) < 0.001,
                            "{name} edge={id} scale={scale} points={controls:?} expected={expected:?}"
                        );
                    }
                    // 独立计算贝塞尔中点，确认实际拾取也沿同一路径。
                    let [a0, c0, c1, a1] = expected.map(Pos2::from);
                    let mid = (a0.to_vec2() + 3. * (c0.to_vec2() + c1.to_vec2()) + a1.to_vec2())
                        * (scale / 8.);
                    assert!(seg.hit(Mode::Spline, a, b, scale, mid.to_pos2()));
                }
                total += 1;
            }
        }
        assert_eq!(total, 27);
        println!(
            "wire_modes paths={} scales=3 subsegment_hits={picks}",
            total * 2
        );
        println!("stacked_curves segments={total} scales=3 controls=match opacity=match hit=match");
        Ok(())
    }
}
