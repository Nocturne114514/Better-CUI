//! 隐藏单条连线时将端口变成成对标签。世界坐标排布不随缩放漂移。
//! 绘制与拾取共享同一对矩形，缩放、遮挡和多条边共用输出时仍按真实位置响应。
use super::*;
use crate::route_view::{Badge, Mode, Reveal};

pub(super) struct Pair {
    edge: usize,
    rects: [Rect; 2],
}

/// 对齐原版的顺序，同一节点先处理输出，再按端口高度、槽位和边 ID 排序。
/// 同一侧后来的标签不得排在之前标签之上，相交时向下让开 18 + 4 个单位。
pub(super) fn layout(g: &V, badges: &[Badge], width: impl Fn(&str) -> f32) -> Vec<Pair> {
    let mut order = Vec::with_capacity(2 * badges.len());
    let mut pairs = Vec::with_capacity(badges.len());
    for (i, b) in badges.iter().enumerate() {
        let l = &g["links"][b.edge];
        let w = width(&b.label) + 12.;
        let rects = std::array::from_fn(|side| {
            let s = b.ports[side];
            let node = slot(l, 1 + 2 * side);
            order.push((
                node.as_i64(),
                text(node),
                side,
                s.y,
                slot(l, 2 + 2 * side).as_u64(),
                slot(l, 0).as_u64(),
                i,
            ));
            Rect::from_min_size(
                pos2(if side == 0 { s.x + 14. } else { s.x - 14. - w }, s.y - 9.),
                vec2(w, 18.),
            )
        });
        pairs.push(Pair {
            edge: b.edge,
            rects,
        });
    }
    order.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.total_cmp(&b.3))
            .then(a.4.cmp(&b.4))
            .then(a.5.cmp(&b.5))
    });
    let mut placed: Vec<Rect> = Vec::with_capacity(order.len());
    let mut prev = None;
    for (num, name, side, _, _, _, i) in order {
        let rect = &mut pairs[i].rects[side];
        let group = (num, name, side);
        let mut y = rect.min.y;
        if let Some((last, top)) = prev
            && last == group
        {
            y = y.max(top);
        }
        // 按底边排序后一次扫描即可处理连续相撞的堆叠，不用每挪一次就从头找。
        for other in &placed {
            if other.top() >= y + 18. {
                break;
            }
            if rect.left() < other.right() && other.left() < rect.right() && y < other.bottom() {
                y = other.bottom() + 4.;
            }
        }
        *rect = Rect::from_min_size(pos2(rect.min.x, y), rect.size());
        let idx = placed.partition_point(|r| r.top() <= y);
        placed.insert(idx, *rect);
        prev = Some((group, y));
    }
    pairs
}

pub(super) fn pick(pairs: &[Pair], at: Pos2) -> Option<usize> {
    pairs
        .iter()
        .find(|pair| pair.rects.iter().any(|r| r.contains(at)))
        .map(|pair| pair.edge)
}

/// 在画普通连线前完成命中，便于共用分线点在同一帧使用一致的切线。
pub(super) fn prepare(
    p: &Painter,
    badges: &[Badge],
    g: &V,
    hover: Option<Pos2>,
) -> (Vec<Pair>, Reveal) {
    let pairs = layout(g, badges, |label| {
        p.layout_no_wrap(label.to_owned(), FontId::proportional(11.), FG)
            .size()
            .x
    });
    let hot = hover.and_then(|pos| pick(&pairs, pos));
    let reveal = pairs
        .iter()
        .zip(badges)
        .find(|(pair, _)| Some(pair.edge) == hot)
        .map(|(pair, b)| b.reveal(pair.rects[0].right_center(), pair.rects[1].left_center()))
        .unwrap_or_default();
    (pairs, reveal)
}

pub(super) fn paint(
    p: &Painter,
    canvas: &Canvas,
    badges: &[Badge],
    pairs: &[Pair],
    mode: Mode,
    reveal: &Reveal,
) {
    let z = canvas.zoom;
    let width = (z * 3.).max(1.);
    // 全部回显线都放在标签之下，避免长路径覆盖无关标签的文字。
    for seg in &reveal.segments {
        let (a, b) = (canvas.screen(seg.a), canvas.screen(seg.b));
        if mode == Mode::Spline {
            super::spline::draw(p, seg.spline(a, b, z, width), width);
        } else {
            links::draw(p, seg.polyline(mode, a, b, z), width, seg.color);
        }
    }
    for (pair, b) in pairs.iter().zip(badges) {
        let [a, d] = pair.rects.map(|r| canvas.rect(r));
        for (side, r) in [a, d].into_iter().enumerate() {
            let s = canvas.screen(b.ports[side]);
            if !p
                .clip_rect()
                .intersects(r.union(Rect::from_two_pos(s, r.center())))
            {
                continue;
            }
            let tip = if side == 0 {
                r.left_center() + vec2(2. * z, 0.)
            } else {
                r.right_center() - vec2(2. * z, 0.)
            };
            p.line_segment([s, tip], ((3. * z).max(1.), b.color));
            p.rect_filled(r, 9. * z, b.color);
            if 11. * z >= 5. {
                let ink = if b.color.intensity() > 0.48 {
                    C::BLACK
                } else {
                    C::WHITE
                };
                p.with_clip_rect(r.intersect(p.clip_rect())).text(
                    r.center() + vec2(0., z),
                    Align2::CENTER_CENTER,
                    &b.label,
                    zoom_font((11. * z).min(64.), p.pixels_per_point()),
                    ink,
                );
            }
        }
    }
    // 只补上悬停临时出现的点；常显点继续由普通图层统一绘制并响应拖动。
    for &(_, pos, tint) in &reveal.dots {
        super::reroute_dot(p, canvas.screen(pos), z, tint, 1.);
    }
}

pub(crate) struct Rename {
    id: V,
    name: String,
    focus: bool,
}
impl Rename {
    pub(super) fn new(g: &V, link: &V) -> Self {
        Self {
            id: slot(link, 0).clone(),
            name: text(&presentation::get(g, link)["label"]).into(),
            focus: true,
        }
    }
}

/// 名称只在确认时进入工作流，取消和 Esc 不产生撤销条目。
pub(super) fn dialog(ctx: &egui::Context, state: &mut Option<Rename>, actions: &mut Vec<Action>) {
    let Some(mut edit) = state.take() else { return };
    let mut cancel = false;
    let mut apply = false;
    let modal = egui::Modal::new(egui::Id::unique("link-name")).show(ctx, |ui| {
        ui.heading("重命名连线");
        let field = ui.add(
            egui::TextEdit::singleline(&mut edit.name)
                .desired_width(300.)
                .hint_text("留空时显示端口类型"),
        );
        if edit.focus {
            field.request_focus();
            edit.focus = false;
        }
        apply = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            apply |= ui.button("确定").clicked();
            cancel = ui.button("取消").clicked();
        });
    });
    if apply {
        actions.push(Action::LinkAppearance(
            edit.id,
            presentation::Change::Rename(edit.name),
        ));
    } else if !cancel && !modal.should_close() && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *state = Some(edit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 在内存副本一次隐藏所有线，检查密集标签的避让、两端命中和回显拓扑。
    /// 这里核对几何层，刻意不绕过实际使用时来自节点或菜单的遮挡保护。
    #[test]
    fn badge_reveal_local_graphs() -> anyhow::Result<()> {
        let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
            return Ok(());
        };
        let (mut files, mut scopes, mut total, mut count, mut routed, mut dots) =
            (0, 0, 0, 0, 0, 0);
        let cpu = crate::native::Cpu::new();
        let mut inserted = 0;
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let doc = load(&path)?;
            files += 1;
            for sub in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
                let source = graph(&doc, sub);
                let links = list(&source["links"]);
                if links.is_empty() {
                    continue;
                }
                total += links.len();
                let mut copy = source.clone();
                for edge in links {
                    presentation::update(
                        &mut copy,
                        slot(edge, 0),
                        presentation::Change::Hide(true),
                    )?;
                }
                let geo = Geometry::new(&copy, &V::Null, subgraphs(&doc));
                let badges = &geo.links.badges;
                let mut pairs = vec![];
                cpu.ctx
                    .run_ui(egui::RawInput::default(), |ui| {
                        pairs = prepare(ui.painter(), badges, &copy, None).0;
                    })
                    .textures_delta
                    .clear();
                for (pair, badge) in pairs.iter().zip(badges) {
                    let [a, b] = pair.rects;
                    anyhow::ensure!(
                        pick(&pairs, a.center()) == Some(pair.edge)
                            && pick(&pairs, b.center()) == Some(pair.edge),
                        "重叠标签无法独立拾取"
                    );
                    let path = badge.reveal(a.right_center(), b.left_center());
                    anyhow::ensure!(
                        path.segments
                            .first()
                            .is_some_and(|s| s.a == a.right_center())
                            && path.segments.last().is_some_and(|s| s.b == b.left_center()),
                        "回显端点漂移"
                    );
                    for seg in &path.segments {
                        anyhow::ensure!(
                            seg.spline(seg.a, seg.b, 1., 3.)
                                .points
                                .iter()
                                .all(|p| p.is_finite()),
                            "回显控制点无效"
                        );
                    }
                    dots += path.dots.len();
                    routed += usize::from(path.segments.len() > 1);
                    count += 1;
                }
                // 本机样本原先没有分线点。另取每个画布的一条可用边，
                // 在独立副本通过正式插点逻辑添加偏离直线的拐点，检查
                // 隐藏之后回显的圆心、两段端点和切线方向，不用此结果替代原件计数。
                if let Some(badge) = badges.first() {
                    let edge = badge.edge;
                    let mid = badge.ports[0].lerp(badge.ports[1], 0.5) + vec2(0., 75.);
                    let (mut routed_graph, id) =
                        crate::routes::insert(&doc, sub, Piece { edge, end: None }, mid)?;
                    presentation::update(
                        &mut routed_graph,
                        slot(&links[edge], 0),
                        presentation::Change::Hide(true),
                    )?;
                    let view = Geometry::new(&routed_graph, &V::Null, subgraphs(&doc));
                    let routed_badge = view
                        .links
                        .badges
                        .iter()
                        .find(|b| b.edge == edge)
                        .ok_or_else(|| anyhow::anyhow!("插点后标签丢失"))?;
                    let endpoints =
                        layout(&routed_graph, std::slice::from_ref(routed_badge), |label| {
                            cpu.ctx.fonts_mut(|f| {
                                f.layout_no_wrap(label.to_owned(), FontId::proportional(11.), FG)
                                    .size()
                                    .x
                            })
                        });
                    let [a, b] = endpoints[0].rects;
                    let path = routed_badge.reveal(a.right_center(), b.left_center());
                    let at = path
                        .segments
                        .iter()
                        .position(|s| s.piece.end == Some(id))
                        .ok_or_else(|| anyhow::anyhow!("回显未经过新分线点"))?;
                    let before = &path.segments[at];
                    let after = &path.segments[at + 1];
                    let left = before.spline(before.a, before.b, 1., 3.).points;
                    let right = after.spline(after.a, after.b, 1., 3.).points;
                    anyhow::ensure!(
                        path.dots.iter().any(|d| d.0 == id && d.1 == mid)
                            && left[3] == mid
                            && right[0] == mid,
                        "分线回显错位"
                    );
                    let (incoming, outgoing) = (left[3] - left[2], right[1] - right[0]);
                    if incoming.length() > 0.1 && outgoing.length() > 0.1 {
                        anyhow::ensure!(
                            incoming.normalized().dot(outgoing.normalized()) > 0.999,
                            "入线和出线切向不一致"
                        );
                    }
                    inserted += 1;
                }
                scopes += 1;
            }
        }
        println!(
            "badge_reveal_local files={files} scopes={scopes} links={total} pairs={count} routed={routed} dots={dots} inserted_copies={inserted} submitted=0 written=0"
        );
        Ok(())
    }

    /// 原版 Canvas2D 的实际 11px 字宽作为独立输入。核对六个标签锚点及让位，
    /// Rust 的端口各内缩 8，浏览器为 9，行距分别为 22 和 20。
    #[test]
    fn link_badges_browser_layout() {
        let mut g = parse(include_str!("../../examples/stacked-reroutes.json")).unwrap();
        g["extra"]["linkPresentation"] = serde_json::json!({"2":{"label":"Base","hidden":true},
            "6":{"label":"Branch","hidden":true},"3":{"hidden":true},"1":{"label":"Keep"}});
        let geometry = Geometry::new(&g, &V::Null, &[]);
        let lines = &geometry.links;
        assert_eq!(lines.badges.len(), 3);
        assert!(
            lines
                .segments
                .iter()
                .all(|s| ![1, 2, 5].contains(&s.piece.edge))
        );
        let pairs = layout(&g, &lines.badges, |label| match label {
            "Base" => 24.31494,
            "Branch" => 36.24951,
            "IMAGE" => 35.79297,
            _ => panic!("不应显示这个标签"),
        });
        for (pair, expected) in pairs.iter().zip([
            [(241., 15.), (585.685, 155.)],
            [(241., 232.), (574.207, 175.)],
            [(241., 37.), (573.7505, -142.)],
        ]) {
            for (r, (x, y)) in pair.rects.iter().zip(expected) {
                let at = r.left_center() + vec2(6., 1.);
                // 原版 fillText 的文字基线。端口行距已同步，不能再补偿旧偏移。
                assert!(
                    (at.x - x).abs() < 0.001 && (at.y - y).abs() < 0.001,
                    "{at:?} vs {x} {y}"
                );
                assert_eq!(pick(&pairs, at), Some(pair.edge));
            }
        }
        assert_eq!(pairs[2].rects[0].top() - pairs[0].rects[0].top(), 22.);
        presentation::update(
            &mut g,
            &serde_json::json!(2),
            presentation::Change::Hide(false),
        )
        .unwrap();
        let restored = Geometry::new(&g, &V::Null, &[]);
        assert!(restored.links.marks.len() > lines.marks.len());
    }
}
