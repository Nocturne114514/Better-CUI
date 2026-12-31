//! 只提取定位和展示所需的错误信息。后端还可能返回运行时张量、堆栈、
//! 全部输入与模型列表，不把这些对象放进窗口队列或工作流文件。
use crate::graph::{key, list, text};
use serde_json::Value as V;
use std::fmt;

pub(crate) const LIMIT: usize = 96;

#[derive(Debug, Clone)]
pub(crate) struct Issue {
    pub path: String,
    pub class: String,
    pub input: String,
    pub stage: &'static str,
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Issue {}

/// 标识符不能截短，避免长 ID 误指向另一个节点。超限时只展示原因。
fn identifier(s: &str) -> String {
    if s.len() <= 2048 {
        s.to_owned()
    } else {
        String::new()
    }
}

fn summary(s: &str) -> String {
    let mut chars = s.trim().chars();
    let mut msg: String = chars.by_ref().take(768).collect();
    if chars.next().is_some() {
        msg.push('…');
    }
    msg
}

impl Issue {
    /// 编译阶段保留原错误文字，调用方可以 downcast 获得实例路径，无需匹配译文。
    pub fn local(path: &str, class: &str, input: &str, message: String) -> Self {
        Self {
            path: identifier(path),
            class: identifier(class),
            input: identifier(input),
            stage: "编译",
            message,
        }
    }

    fn validation(id: &str, class: &str, error: &V) -> Self {
        let info = &error["extra_info"];
        let title = summary(text(&error["message"]));
        let detail = summary(text(&error["details"]));
        let message = match (title.is_empty(), detail.is_empty() || detail == title) {
            (true, true) => "后端未提供具体原因".to_owned(),
            (true, false) => detail,
            (_, true) => title,
            _ => format!("{title} · {detail}"),
        };
        Self {
            path: identifier(id),
            class: identifier(class),
            input: identifier(text(&info["input_name"])),
            stage: "校验",
            message,
        }
    }

    /// 成功入队也可能包含部分输出校验失败。此时必须继续跟踪已接受的输出。
    /// 多保留一项作为截断标志，避免在大型无效图中创建无界的界面列表。
    pub fn response(body: &V) -> Vec<Self> {
        let mut items = Vec::new();
        for (id, node) in body["node_errors"].as_object().into_iter().flatten() {
            for error in list(&node["errors"]) {
                let mut issue = Self::validation(id, text(&node["class_type"]), error);
                // 仅列出后端明确报告的受影响输出，不在本地推测分支依赖。
                // 同一错误可对应很多输出，前八个完整编号供悬停查看。
                let outputs = list(&node["dependent_outputs"]);
                if !outputs.is_empty() {
                    let names = outputs
                        .iter()
                        .take(8)
                        .filter_map(|v| v.as_str())
                        .filter(|v| v.len() <= 96)
                        .map(|v| format!("#{v}"))
                        .collect::<Vec<_>>();
                    let tail = if names.len() < outputs.len() {
                        " …"
                    } else {
                        ""
                    };
                    issue.message.push_str(&format!(
                        "\n受影响的输出 {} 个 · {}{tail}",
                        outputs.len(),
                        names.join("、")
                    ));
                }
                items.push(issue);
                if items.len() > LIMIT {
                    return items;
                }
            }
        }
        // 找不到 class_type 时，ComfyUI 在校验各输出之前就会拒绝整图。
        let error = &body["error"];
        let info = &error["extra_info"];
        if items.is_empty() && !info["node_id"].is_null() {
            items.push(Self::validation(
                &key(&info["node_id"]),
                text(&info["class_type"]),
                error,
            ));
        }
        items
    }

    /// WebSocket 和历史记录使用同一消息体。中止事件不会经过此处。
    pub fn runtime(data: &V) -> Self {
        let kind = summary(text(&data["exception_type"]));
        let message = summary(text(&data["exception_message"]));
        let path = if data["node_id"].is_null() {
            String::new()
        } else {
            identifier(&key(&data["node_id"]))
        };
        Self {
            path,
            class: identifier(text(&data["node_type"])),
            input: String::new(),
            stage: "执行",
            message: if kind.is_empty() {
                message
            } else {
                format!("{kind} · {message}")
            },
        }
    }
}
