//! LoRA Manager 的行拖动、批量缩放和整列启用操作。所有手势只在抬起时提交一次。
//! 列表按执行顺序存储，提示词按照原文中的名称匹配，两者可能有不同的顺序。
use super::*;
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Edit {
    ToggleAll,
    /// before 是删除原行之前的插入缝隙，允许指向最后一行之后。
    Move {
        row: usize,
        before: usize,
    },
    Single {
        row: usize,
        clip: bool,
        dx: f64,
    },
    Scale(f64),
}

/// JS 的 toFixed 在正好一半时向绝对值较大的一侧舍入。两位十进制的精确
/// 中点若能由二进制表示，必为 1/8 的奇数倍。其他数按真实浮点值舍入，
/// 避免直接乘以 100 把 1.005 等略低于中点的值送到错误的一侧。
fn rounded(x: f64) -> f64 {
    let x = x.clamp(-10., 10.);
    let eighths = x * 8.;
    if eighths.fract() == 0. && eighths as i32 % 2 != 0 {
        (x * 100.).round() / 100.
    } else {
        format!("{x:.2}").parse().unwrap_or(x)
    }
}

impl Edit {
    /// 按按下时的文档和总位移计算，预览与提交共用同一条公式。画布缩放不改变灵敏度。
    pub fn weights(self, index: usize, row: &V) -> Option<(f64, f64)> {
        let model = number(&row["strength"])?;
        let clip = if row["clipStrength"].is_null() {
            model
        } else {
            number(&row["clipStrength"])?
        };
        match self {
            Self::Single {
                row: i,
                clip: separate,
                dx,
            } if i == index && dx.is_finite() => {
                if separate {
                    split_weight(row).then(|| (model, rounded(clip + dx * 0.001)))
                } else {
                    let next = rounded(model + dx * 0.001);
                    Some((next, if row["expanded"] == false { next } else { clip }))
                }
            }
            Self::Scale(dx) if dx.is_finite() => {
                let factor = (1. + dx * 0.0005).clamp(0.01, 3.);
                Some((rounded(model * factor), rounded(clip * factor)))
            }
            _ => None,
        }
    }

    /// 用户文件可能包含重名或未完成的标签。先核对本次要写入的全部名称，
    /// 任何一项不匹配都不更改文档。切换和排序不需要改动标签文本。
    pub fn apply(self, n: &mut V) -> Result<bool> {
        ensure!(lora_list(text(&n["type"])), "LoRA 节点已变化");
        let keys = keys(n).context("未知的 LoRA 列表")?;
        let l = index(&keys, "loras").context("没有 LoRA 控件")?;
        let v = &n["widgets_values"];
        let rows = crate::controls::local(n, &keys, v, "loras")
            .context("LoRA 列表由上游提供")?
            .as_array()
            .context("无法读取 LoRA 列表")?;
        ensure!(
            !rows.is_empty() && rows.iter().all(|r| r["name"].is_string()),
            "LoRA 列表为空或条目格式无效"
        );
        let mut next = rows.clone();
        let mut update = None;
        match self {
            Self::ToggleAll => {
                let enabled = rows.iter().any(|r| r["active"] != true);
                for r in &mut next {
                    r["active"] = json!(enabled);
                }
            }
            Self::Move { row, before } => {
                ensure!(row < rows.len() && before <= rows.len(), "LoRA 列表已改变");
                let moved = next.remove(row);
                next.insert(before - usize::from(before > row), moved);
            }
            Self::Single { .. } | Self::Scale(_) => {
                let t = index(&keys, "text").context("没有标签控件")?;
                let source = crate::controls::local(n, &keys, v, "text")
                    .context("LoRA 标签由上游提供")?
                    .as_str()
                    .context("无法读取 LoRA 标签")?;
                let range = match self {
                    Self::Single { row, .. } => {
                        ensure!(row < rows.len(), "LoRA 条目已变化");
                        row..row + 1
                    }
                    _ => 0..rows.len(),
                };
                for i in range {
                    let (m, c) = self
                        .weights(i, &rows[i])
                        .context("无法解析模型或 CLIP 权重")?;
                    // 箭头返回字符串，拖动则写 JSON 数字。独立调节不转换另一列的数据类型。
                    if !matches!(self, Self::Single { clip: true, .. }) {
                        next[i]["strength"] = json!(m);
                    }
                    if !matches!(self, Self::Single { clip: false, .. })
                        || rows[i]["expanded"] == false
                    {
                        next[i]["clipStrength"] = json!(c);
                    }
                }
                if next == *rows {
                    return Ok(false);
                }
                let updated = match self {
                    Self::Single { row, .. } => replace_weight(source, rows, &next[row])?,
                    _ => scale_text(source, &next)?,
                };
                update = Some((t, updated));
            }
        }
        if next == *rows {
            return Ok(false);
        }
        if let Some((t, s)) = update {
            n["widgets_values"][t] = json!(s);
        }
        n["widgets_values"][l] = V::Array(next);
        Ok(true)
    }

    pub fn changes_sources(self) -> bool {
        matches!(self, Self::ToggleAll | Self::Move { .. })
    }
}

/// 一次扫描同步所有标签，禁用行也要缩放。保留显式双权重、标签外的标点和换行。
fn scale_text(s: &str, rows: &[V]) -> Result<String> {
    let mut by_name: HashMap<_, _> = rows.iter().map(|r| (text(&r["name"]), r)).collect();
    let parsed = tags(s);
    ensure!(
        by_name.len() == rows.len() && parsed.len() == s.matches("<lora:").count(),
        "存在重名或未完成的 LoRA 标签"
    );
    let mut out = String::with_capacity(s.len());
    let mut end = 0;
    for (range, old) in parsed {
        let name = text(&old["name"]);
        let row = by_name.remove(name).context("标签与 LoRA 列表不匹配")?;
        let m = number(&row["strength"]).context("模型权重无效")?;
        let c = number(&row["clipStrength"]).context("CLIP 权重无效")?;
        out.push_str(&s[end..range.start]);
        if old["expanded"] == true || row["expanded"] == true || m != c {
            out.push_str(&format!("<lora:{name}:{m:.2}:{c:.2}>"));
        } else {
            out.push_str(&format!("<lora:{name}:{m:.2}>"));
        }
        end = range.end;
    }
    ensure!(by_name.is_empty(), "标签与 LoRA 列表不匹配");
    out.push_str(&s[end..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lora_list_limits_and_rollback() -> Result<()> {
        let mut n = json!({"type":STACKER,"widgets_values":["前 <lora:b:2>  ,  <lora:a:0.5:1> 后",[
            {"name":"a","strength":0.5,"clipStrength":1,"expanded":true,"active":false,"custom":8},
            {"name":"b","strength":2,"clipStrength":2,"expanded":false,"active":true}
        ]]});
        assert_eq!(rounded(0.125), 0.13);
        assert_eq!(rounded(-0.125), -0.13);
        assert_eq!(rounded(1.005), 1.0);
        assert!(Edit::Scale(10000.).apply(&mut n)?);
        assert_eq!(
            n["widgets_values"][0],
            "前 <lora:b:6.00>  ,  <lora:a:1.50:3.00> 后"
        );
        assert!(
            Edit::Single {
                row: 0,
                dx: -30000.,
                clip: true
            }
            .apply(&mut n)?
        );
        assert_eq!(n["widgets_values"][1][0]["clipStrength"], -10.);
        assert!(Edit::Move { row: 0, before: 2 }.apply(&mut n)?);
        assert_eq!(n["widgets_values"][1][1]["custom"], 8);
        assert!(!Edit::Move { row: 0, before: 1 }.apply(&mut n)?);
        n["widgets_values"][0] = json!("<lora:a:0.2><lora:a:0.4>");
        let original = n.clone();
        assert!(Edit::Scale(250.).apply(&mut n).is_err());
        assert_eq!(n, original);
        n["inputs"] = json!([{"name":"loras","link":1}]);
        assert!(Edit::ToggleAll.apply(&mut n).is_err());
        Ok(())
    }
}
