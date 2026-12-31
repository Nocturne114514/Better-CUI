//! 分组的命中、拖动和贴合使用同一套世界坐标。整数边界在缩放后可能有浮点误差，
//! 因此不把图形先转到屏幕再判断是否属于分组。
use crate::canvas::pinned;
use crate::graph::{list, num, pair, set_pair};
use anyhow::{Result, ensure};
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use serde_json::{Value as V, json};
use std::{collections::HashSet, sync::Arc};

/// LiteGraph 的中心点命中规则是左上含、右下不含。在相邻两组共边时不能重复计入。
pub(crate) fn contains(frame: Rect, p: Pos2) -> bool {
    p.x >= frame.left() && p.x < frame.right() && p.y >= frame.top() && p.y < frame.bottom()
}

pub(crate) fn group_rect(item: &V) -> Result<Rect> {
    let b = list(&item["bounding"]);
    ensure!(
        b.len() >= 4
            && b[..4]
                .iter()
                .all(|x| x.as_f64().is_some_and(|n| n.abs() < 1e8)),
        "无效的分组边框"
    );
    let rect = Rect::from_min_size(pos2(num(&b[0]), num(&b[1])), vec2(num(&b[2]), num(&b[3])));
    ensure!(rect.is_positive(), "无效的分组尺寸");
    Ok(rect)
}

/// 仅部分重叠的框不属于彼此。重合的框也不能互相充当子项。
pub(crate) fn nested(outer: Rect, item: &V) -> Option<Rect> {
    let rect = group_rect(item).ok()?;
    (outer != rect && outer.contains_rect(rect)).then_some(rect)
}

/// 拖动命令使用内部成员表，不把组内节点加入 UI 选区。松手后按 P 应固定
/// 分组本身，删除、复制或右键操作也不能误套用到组内所有节点。
#[derive(Default)]
pub(crate) struct Members {
    pub frames: Vec<usize>,
    pub nodes: Vec<usize>,
    pub points: HashSet<u64>,
}

impl Members {
    fn outer(index: usize) -> Self {
        Self {
            frames: vec![index],
            ..Default::default()
        }
    }

    /// 首次选中时原版会在第一段移动后刷新一次分组菜单。此时节点仍持有上帧
    /// boundingRect，但子框与分线点的位置已经更新。这里预计算相同结果，
    /// 不依赖 Rust 的绘制次数，后续位移也不会不断吸入途经的对象。
    fn collect(
        g: &V,
        rects: &[Rect],
        index: usize,
        before: Rect,
        delta: Vec2,
        carry: bool,
    ) -> Self {
        let frame = before.translate(delta);
        let mut result = Self::outer(index);
        for (i, rect) in rects.iter().enumerate() {
            if contains(frame, rect.center()) && !pinned(&g["nodes"][i]) {
                result.nodes.push(i);
            }
        }
        // 组是扁平存储，直接扫描所有层级（包括屏幕外）。只移动一次，
        // 避免孙组在父组和祖父组中各被平移一次。
        for (i, child) in list(&g["groups"]).iter().enumerate() {
            if i == index || pinned(child) || child["locked"] == true {
                continue;
            }
            if (carry && nested(before, child).is_some()) || nested(frame, child).is_some() {
                result.frames.push(i);
            }
        }
        for p in crate::routes::geometry_points(g) {
            if let Some(id) = p["id"].as_u64() {
                let pos = Pos2::from(pair(&p["pos"]));
                if (carry && contains(before, pos)) || contains(frame, pos) {
                    result.points.insert(id);
                }
            }
        }
        result
    }

    /// 先验证整组目标。分线点的 ID 和位移也要全部有效，再写入其它对象。
    pub fn translate(&self, g: &mut V, delta: Vec2) -> Result<()> {
        for &i in &self.frames {
            let group = &g["groups"][i];
            group_rect(group)?;
            ensure!(!pinned(group) && group["locked"] != true, "分组已固定");
        }
        translate_items(g, &self.nodes, &self.points, delta)?;
        for &i in &self.frames {
            let b = &mut g["groups"][i]["bounding"];
            b[0] = json!(num(&b[0]) + delta.x);
            b[1] = json!(num(&b[1]) + delta.y);
        }
        Ok(())
    }
}

/// 普通拖动和整组拖动共用同一个写入路径。保留对象格式的 pos 以及扩展字段。
pub(crate) fn translate_items(
    g: &mut V,
    nodes: &[usize],
    points: &HashSet<u64>,
    delta: Vec2,
) -> Result<()> {
    ensure!(
        nodes.iter().all(|&i| g["nodes"][i].is_object()),
        "拖动选区已失效"
    );
    if !points.is_empty() {
        crate::routes::translate(g, points, delta)?;
    }
    for &i in nodes {
        let node = &mut g["nodes"][i];
        if !pinned(node) {
            let pos = &mut node["pos"];
            let [x, y] = pair(pos);
            set_pair(pos, [x + delta.x, y + delta.y]);
        }
    }
    Ok(())
}

/// 保存一次指针捕获期间的成员。Ctrl 只影响当前位移，松手吸附仍按完整成员表。
pub(crate) struct Motion {
    outer: Arc<Members>,
    pub members: Arc<Members>,
    refresh: Option<Rect>,
}

impl Motion {
    pub fn begin(g: &V, rects: &[Rect], index: usize, selected: bool) -> Option<Self> {
        let before = group_rect(&g["groups"][index]).ok()?;
        Some(Self {
            outer: Arc::new(Members::outer(index)),
            members: Arc::new(Members::collect(g, rects, index, before, Vec2::ZERO, false)),
            refresh: (!selected).then_some(before),
        })
    }

    /// 多选中的节点可能同时处于两个选中的组内。按下时把成员取并集，
    /// 避免父子嵌套或节点已选中时一次位移重复应用。Ctrl 仅暂停携带隐式成员。
    pub fn selection(
        g: &V,
        rects: &[Rect],
        groups: &std::collections::BTreeSet<usize>,
        nodes: &[usize],
        points: &HashSet<u64>,
    ) -> Self {
        let mut outer = Members {
            nodes: nodes.to_vec(),
            points: points.clone(),
            ..Default::default()
        };
        let mut members = Members {
            nodes: nodes.to_vec(),
            points: points.clone(),
            ..Default::default()
        };
        for &i in groups {
            let item = &g["groups"][i];
            if pinned(item) || item["locked"] == true {
                continue;
            }
            let Ok(bounds) = group_rect(item) else {
                continue;
            };
            outer.frames.push(i);
            let batch = Members::collect(g, rects, i, bounds, Vec2::ZERO, false);
            members.frames.extend(batch.frames);
            members.nodes.extend(batch.nodes);
            members.points.extend(batch.points);
        }
        for ids in [&mut members.frames, &mut members.nodes] {
            ids.sort_unstable();
            ids.dedup();
        }
        Self {
            outer: Arc::new(outer),
            members: Arc::new(members),
            refresh: None,
        }
    }

    pub fn step(&mut self, g: &V, rects: &[Rect], delta: Vec2, ctrl: bool) -> Arc<Members> {
        let moved = if ctrl {
            self.outer.clone()
        } else {
            self.members.clone()
        };
        if let Some(before) = self.refresh.take() {
            self.members = Arc::new(Members::collect(
                g,
                rects,
                self.outer.frames[0],
                before,
                delta,
                !ctrl,
            ));
        }
        moved
    }
}
