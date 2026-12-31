//! 多选节点的对齐和均匀分布。坐标始终在当前工作流的世界空间计算，
//! 不引入相机缩放、标题栏、投影、临时预览或折叠外观的尺寸。
pub mod grid;
pub(crate) mod groups;
use crate::graph::{key, list};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug)]
pub enum Placement {
    Top,
    Bottom,
    Left,
    Right,
    Horizontal,
    Vertical,
    MoveX(i16),
    MoveY(i16),
}

#[derive(Clone, Copy)]
struct Span {
    index: usize,
    start: f64,
    length: f64,
}
impl Span {
    fn end(self) -> f64 {
        self.start + self.length
    }
}

/// 同时支持数组与老工作流中带 "0"/"1" 键的对象。保留双精度，
/// 例如三等分产生的小数不能因多次保存而逐步偏移。
fn component(value: &V, axis: usize) -> Option<f64> {
    if value.is_object() {
        value[["0", "1"][axis]].as_f64()
    } else {
        value[axis].as_f64()
    }
}

/// 只暂存变动的一个坐标。整组选区验证完成后才允许 App 写入撤销历史。
pub struct Plan {
    axis: usize,
    moves: Vec<(usize, f64)>,
}

impl Plan {
    pub fn len(&self) -> usize {
        self.moves.len()
    }

    /// 调用者在同一个事件内提交。保留另一轴的数值表示和坐标内的额外字段。
    pub fn apply(self, graph: &mut V) {
        for (i, value) in self.moves {
            let p = &mut graph["nodes"][i]["pos"];
            if p.is_object() {
                p[["0", "1"][self.axis]] = json!(value);
            } else {
                p[self.axis] = json!(value);
            }
        }
    }
}

impl Placement {
    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "顶端对齐",
            Self::Bottom => "底端对齐",
            Self::Left => "左对齐",
            Self::Right => "右对齐",
            Self::Horizontal => "水平分布",
            Self::Vertical => "垂直分布",
            Self::MoveX(d) if d < 0 => "向左移动一格",
            Self::MoveX(_) => "向右移动一格",
            Self::MoveY(d) if d < 0 => "向上移动一格",
            Self::MoveY(_) => "向下移动一格",
        }
    }

    /// 右击选中的节点时以它为基准。没有基准时，以选区相应方向的外沿为准。
    /// 原版的显式排列命令能移动固定节点，固定标记不变，普通拖动仍受限制。
    pub fn plan(self, graph: &V, selection: &[usize], anchor: Option<usize>) -> Result<Plan> {
        use Placement::*;
        let axis = usize::from(matches!(self, Top | Bottom | Vertical | MoveY(_)));
        let delta = match self {
            MoveX(d) | MoveY(d) => Some(f64::from(d)),
            _ => None,
        };
        let nodes = list(&graph["nodes"]);
        ensure!(
            !selection.is_empty() && (delta.is_some() || selection.len() >= 2),
            "需要选择更多节点"
        );
        let mut seen = HashSet::new();
        let mut spans = Vec::with_capacity(selection.len());
        for &index in selection {
            let n = nodes.get(index).context("节点选区已失效")?;
            ensure!(seen.insert(index), "节点选区重复");
            let start = component(&n["pos"], axis)
                .with_context(|| format!("#{} 缺少坐标", key(&n["id"])))?;
            let mut length = component(&n["size"], axis).unwrap_or_default();
            // 旧版图库插件把滚动内容高度误写成尺寸，与原生画布共用修正值。
            if axis == 1 && n["type"] == crate::board::CLASS {
                length = f64::from(crate::board::size(n)[1]);
            }
            if delta.is_none() && !matches!(self, Left | Top) {
                ensure!(
                    length.is_finite() && length >= 0. && component(&n["size"], axis).is_some(),
                    "#{} 缺少有效尺寸",
                    key(&n["id"])
                );
            }
            spans.push(Span {
                index,
                start,
                length,
            });
        }
        ensure!(
            anchor.is_none_or(|i| seen.contains(&i)),
            "对齐基准已离开选区"
        );
        let mut plan = Plan {
            axis,
            moves: vec![],
        };
        let mut place = |span: Span, value: f64| -> Result<()> {
            // graph::validate 用 f32 校验可绘制范围。非法结果必须在修改前拒绝。
            ensure!((value as f32).abs() < 1e8, "排列结果超出画布范围");
            if (span.start - value).abs() > 1e-9 {
                plan.moves.push((span.index, value));
            }
            Ok(())
        };
        if let Some(delta) = delta {
            for span in spans {
                place(span, span.start + delta)?;
            }
        } else if matches!(self, Horizontal | Vertical) {
            // 按起点稳定排序，同坐标时保留选择顺序。最远边不一定属于
            // 最后一个起点。空间不足时允许负间隙，不能偷偷扩张选区。
            let sum: f64 = spans.iter().map(|s| s.length).sum();
            let end = spans
                .iter()
                .map(|s| s.end())
                .fold(f64::NEG_INFINITY, f64::max);
            spans.sort_by(|a, b| {
                a.start
                    .partial_cmp(&b.start)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut cursor = spans[0].start;
            let gap = (end - cursor - sum) / (spans.len() - 1) as f64;
            for (rank, span) in spans.into_iter().enumerate() {
                place(span, cursor + gap * rank as f64)?;
                cursor += span.length;
            }
        } else {
            let far = matches!(self, Right | Bottom);
            let refs = spans.iter().filter(|s| anchor.is_none_or(|i| i == s.index));
            let edge = if far {
                refs.map(|s| s.end()).reduce(f64::max)
            } else {
                refs.map(|s| s.start).reduce(f64::min)
            }
            .context("找不到对齐基准")?;
            for span in spans {
                place(span, if far { edge - span.length } else { edge })?;
            }
        }
        Ok(plan)
    }
}
