//! 一些旧版后端会把 Python 的 NaN 一并写入执行记录。仅忽略节点级
//! is_changed 缓存状态，不改变输入值、工作流、字符串正文或用户文件。
use serde_json::Value;

pub(super) fn parse(raw: &str) -> serde_json::Result<Value> {
    let original = match serde_json::from_str(raw) {
        Ok(value) => return Ok(value),
        Err(err) => err,
    };
    if !raw.contains("NaN") {
        return Err(original);
    }
    let bytes = raw.as_bytes();
    let mut clean = String::new();
    let (mut i, mut copied, mut depth) = (0, 0, 0usize);
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.saturating_sub(1),
            b'"' => {
                let start = i;
                i += 1;
                // 跳过整个字符串，包括转义引号和双反斜杠。仅在 ASCII
                // 引号和标记的边界切片，UTF-8 多字节字符保持原始字节。
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                if i >= bytes.len() {
                    return Err(original);
                }
                if depth == 2
                    && &raw[start..=i] == r#""is_changed""#
                    && let Some(end) = cache_marker(&raw[i + 1..])
                {
                    clean.push_str(&raw[copied..=i]);
                    clean.push_str(":null");
                    i += end;
                    copied = i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if copied == 0 {
        return Err(original);
    }
    clean.push_str(&raw[copied..]);
    // 剩余部分仍交给标准解析器验证，输入中的 NaN 或其他坏字段必须报错。
    serde_json::from_str(&clean)
}

/// 只匹配标量和单元素数组两种完整值。返回需替换的字节数，不吞掉逗号。
fn cache_marker(s: &str) -> Option<usize> {
    let ws = |c: char| matches!(c, ' ' | '\r' | '\n' | '\t');
    let value = s
        .trim_start_matches(ws)
        .strip_prefix(':')?
        .trim_start_matches(ws);
    let tail = if let Some(inner) = value.strip_prefix('[') {
        inner
            .trim_start_matches(ws)
            .strip_prefix("NaN")?
            .trim_start_matches(ws)
            .strip_prefix(']')?
    } else {
        value.strip_prefix("NaN")?
    };
    tail.trim_start_matches(ws)
        .starts_with([',', '}'])
        .then_some(s.len() - tail.len())
}

#[test]
fn cache_nan_is_local_to_execution_node() {
    let raw = r#"{"1":{"is_changed": NaN,"inputs":{"text":"中文 \"is_changed\": NaN"}},"2":{"is_changed" : [ NaN ]}}"#;
    let v = parse(raw).unwrap();
    assert_eq!(v["1"]["inputs"]["text"], "中文 \"is_changed\": NaN");
    assert!(v["1"]["is_changed"].is_null() && v["2"]["is_changed"].is_null());
    for invalid in [
        r#"{"1":{"inputs":{"is_changed":NaN}}}"#,
        r#"{"1":{"is_changed":[NaN,1]}}"#,
        r#"{"1":{"is_changed":NaN,"inputs":{"seed":NaN}}}"#,
        r#"{"1":{"is_changed":NaNx}}"#,
    ] {
        assert!(parse(invalid).is_err());
    }
}
