//! 画布状态命令。固定与模式只改变当前层，批量折叠还要遍历选中实例的定义。
//! 先收集和校验全部目标，再创建一个撤销点。纯固定选区的无效操作不能清空重做栈。
use super::*;
use crate::canvas::{StateChange, bounds, pinned};
use std::collections::HashMap;

/// 原版按实例路径调用 collapse。两个实例指向同一份定义时，内部标志会翻转两次。
/// 只传播路径数的奇偶性，避免把多层共享定义展开成指数个节点。偶数次访问也要
/// 记录下来，因为从未折叠过的节点在原版两次翻转后会显式保存 collapsed=false。
fn definition_parity(doc: &V, roots: &[V], selected: &[usize]) -> Result<Vec<(usize, bool)>> {
    let defs = subgraphs(doc);
    let index: HashMap<_, _> = defs
        .iter()
        .enumerate()
        .filter_map(|(i, d)| Some((d["id"].as_str()?, i)))
        .collect();
    let child = |n: &V| index.get(n["type"].as_str()?).copied();
    let mut edges = vec![Vec::new(); defs.len()];
    let mut incoming = vec![0usize; defs.len()];
    let mut parity = vec![None; defs.len()];
    let mut queue = Vec::new();
    for &i in selected {
        if let Some(j) = child(&roots[i]) {
            if parity[j].is_none() {
                queue.push(j);
            }
            *parity[j].get_or_insert(false) ^= true;
        }
    }
    // 仅统计可达的引用，未选中的实例不参与本次命令。平行边代表不同实例。
    while let Some(i) = queue.pop() {
        for j in list(&defs[i]["nodes"]).iter().filter_map(child) {
            if parity[j].is_none() {
                parity[j] = Some(false);
                queue.push(j);
            }
            edges[i].push(j);
            incoming[j] += 1;
        }
    }
    queue.extend((0..defs.len()).filter(|&i| parity[i].is_some() && incoming[i] == 0));
    let mut result = Vec::new();
    while let Some(i) = queue.pop() {
        let odd = parity[i].unwrap();
        result.push((i, odd));
        for &j in &edges[i] {
            *parity[j].as_mut().unwrap() ^= odd;
            incoming[j] -= 1;
            if incoming[j] == 0 {
                queue.push(j);
            }
        }
    }
    ensure!(
        incoming.iter().all(|&n| n == 0),
        "子图定义循环引用，未更改折叠状态"
    );
    Ok(result)
}

fn toggle_pin(item: &mut V) {
    if pinned(item) {
        // 原版取消固定时省略键，其它扩展字段原样保留。
        if let Some(flags) = item["flags"].as_object_mut() {
            flags.remove("pinned");
        }
    } else {
        item["flags"]["pinned"] = json!(true);
    }
}

fn can_flag(item: &V) -> Result<()> {
    ensure!(
        item.is_object() && (item["flags"].is_null() || item["flags"].is_object()),
        "标记字段格式异常，已保留原数据"
    );
    Ok(())
}

impl App {
    pub(super) fn change_state(&mut self, change: StateChange) -> Result<()> {
        use StateChange::*;
        let g = self.g();
        let nodes = list(&g["nodes"]);
        let mut ids = self.canvas.selected.clone();
        let groups = self.canvas.selected_groups();
        if let One(i) = change {
            ids = vec![i];
        } else if change == Pin && !groups.is_empty() {
            // 固定只切换明确选择的节点和框，不能把拖动时隐式携带的成员一起固定。
            for &i in groups {
                can_flag(&g["groups"][i])?;
            }
            for &i in &ids {
                can_flag(&g["nodes"][i])?;
            }
            let groups = groups.clone();
            self.checkpoint();
            let edit = self.edit();
            for i in groups {
                toggle_pin(&mut edit["groups"][i]);
            }
            for i in ids {
                toggle_pin(&mut edit["nodes"][i]);
            }
            return Ok(());
        } else if !groups.is_empty() {
            // 静音、旁路与折叠包含框内的节点。成员命中使用完整布局后的节点中心。
            let areas = groups
                .iter()
                .map(|&i| crate::layout::groups::group_rect(&g["groups"][i]))
                .collect::<Result<Vec<_>>>()?;
            for (i, n) in nodes.iter().enumerate() {
                let rect = self
                    .geometry
                    .as_ref()
                    .and_then(|geo| geo.rects.get(i))
                    .copied()
                    .unwrap_or_else(|| bounds(n));
                if areas
                    .iter()
                    .any(|&area| crate::layout::groups::contains(area, rect.center()))
                {
                    ids.push(i);
                }
            }
            ids.sort_unstable();
            ids.dedup();
        }
        ensure!(
            ids.iter().all(|&i| i < nodes.len() && nodes[i].is_object()),
            "节点选择已失效"
        );
        if ids.is_empty() {
            return Ok(());
        }

        if matches!(change, Bypass | Mute) {
            // 混合状态统一设为目标模式；只有全部已是目标模式时才恢复正常。
            let target = if change == Bypass { 4 } else { 2 };
            let mode = if ids.iter().all(|&i| nodes[i]["mode"] == target) {
                0
            } else {
                target
            };
            self.checkpoint();
            let nodes = &mut self.edit()["nodes"];
            for i in ids {
                nodes[i]["mode"] = json!(mode);
            }
            return Ok(());
        }

        ids.sort_unstable();
        ids.dedup();
        let mut targets = Vec::new();
        let mut collect = |scope, i, odd| -> Result<()> {
            let n = &graph(&self.doc, scope)["nodes"][i];
            if change == Pin || !pinned(n) {
                can_flag(n)?;
                targets.push((scope, i, odd));
            }
            Ok(())
        };
        for &i in &ids {
            collect(self.sub, i, true)?;
        }
        if change == Collapse {
            for (idx, odd) in definition_parity(&self.doc, nodes, &ids)? {
                for i in 0..list(&subgraphs(&self.doc)[idx]["nodes"]).len() {
                    collect(Some(idx), i, odd)?;
                }
            }
        }
        if !targets.is_empty() {
            self.checkpoint();
            for (scope, i, odd) in targets {
                let node = &mut graph_mut(&mut self.doc, scope)["nodes"][i];
                if change == Pin {
                    toggle_pin(node);
                } else {
                    node["flags"]["collapsed"] = json!((node["flags"]["collapsed"] == true) ^ odd);
                }
            }
        }
        Ok(())
    }
}

/// 内层同时从根和共享外层到达，深度不同必须合并计数。错误循环必须整体拒绝。
#[test]
fn state_controls_nested_instances_and_cycle() -> Result<()> {
    let roots = vec![
        json!({"type":"a"}),
        json!({"type":"b"}),
        json!({"type":"a"}),
    ];
    let mut doc = json!({"definitions":{"subgraphs":[
        {"id":"a","nodes":[{"type":"b"}]},
        {"id":"b","nodes":[{"type":"c"},{"type":"c"}]},
        {"id":"c","nodes":[{"type":"Note"}]}
    ]}});
    assert_eq!(
        definition_parity(&doc, &roots, &[0, 1])?,
        [(0, true), (1, false), (2, false)]
    );
    assert_eq!(
        definition_parity(&doc, &roots, &[0, 1, 2])?,
        [(0, false), (1, true), (2, false)]
    );
    doc["definitions"]["subgraphs"][2]["nodes"][0]["type"] = json!("a");
    assert!(definition_parity(&doc, &roots, &[0]).is_err());
    Ok(())
}
