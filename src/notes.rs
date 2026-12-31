//! 前端便签的只读排版模型。原文始终由 widgets_values 保存，解析结果不回写，
//! 不加载嵌入图片、不执行 HTML。只有用户确认后，才能将网页交给外部浏览器。
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde_json::{Value as V, json};
use std::sync::Arc;
mod layout;

pub const TYPES: [&str; 2] = ["Note", "MarkdownNote"];

/// 原版两类便签都是虚拟节点，控件按位置和名称各存一份。给新建节点留足编辑空间。
pub fn create(class: &str, pos: [f32; 2]) -> V {
    json!({"type":class,"pos":pos,"size":if class=="Note"{[310,150]}else{[400,280]},
        "mode":0,"flags":{},"inputs":[],"outputs":[],"properties":{},
        "widgets_values":[""],"widgets_values_named":{"text":""},"color":"#432","bgcolor":"#653"})
}

#[derive(Clone, Default)]
struct Style {
    bold: bool,
    em: bool,
    code: bool,
    strike: bool,
    link: Option<Arc<str>>,
}

struct Run {
    text: String,
    style: Style,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Kind {
    #[default]
    Text,
    Heading(usize),
    Code,
    Rule,
    Table(bool),
}

/// 一个段落、列表项或表格行。表格以单元格为单位排版，换行后统一用该行最大高度。
#[derive(Default)]
struct Block {
    kind: Kind,
    cells: Vec<Vec<Run>>,
    depth: usize,
    quote: usize,
    bullet: Option<String>,
}

#[derive(Default)]
pub struct Document {
    blocks: Vec<Block>,
}

#[derive(Default)]
struct Builder {
    doc: Document,
    row: Block,
    lists: Vec<Option<u64>>,
    quote: usize,
    style: Style,
    stack: Vec<Style>,
}

/// 只接受有主机且不带登录信息的普通网页。用规范化后的地址同时显示与打开，
/// 排除文件路径、脚本协议及隐藏在换行符后面的文字。
pub fn web_link(raw: &str) -> Option<Arc<str>> {
    if raw.len() > 4096 || raw.chars().any(char::is_control) {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| Arc::from(url.as_str()))
}

impl Builder {
    fn flush(&mut self) {
        if self.row.cells.is_empty() && self.row.kind != Kind::Rule && self.row.bullet.is_none() {
            return;
        }
        self.row.depth = self.lists.len();
        self.row.quote = self.quote;
        self.doc.blocks.push(std::mem::take(&mut self.row));
    }
    fn add(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        if self.row.cells.is_empty() {
            self.row.cells.push(vec![]);
        }
        self.row.cells.last_mut().unwrap().push(Run {
            text: text.to_owned(),
            style,
        });
    }
    /// 原版也会识别未加方括号的地址。逐段线性扫描，不让长行上的多条链接重复搜索整段。
    fn text(&mut self, mut text: &str) {
        if self.style.link.is_some() || self.row.kind == Kind::Code {
            self.add(text, self.style.clone());
            return;
        }
        while let Some(at) = text.find("http") {
            self.add(&text[..at], self.style.clone());
            text = &text[at..];
            if !(text.starts_with("https://") || text.starts_with("http://")) {
                self.add("http", self.style.clone());
                text = &text[4..];
                continue;
            }
            let end = text
                .find(|c: char| c.is_whitespace() || "<>\\\"，。；、）】".contains(c))
                .unwrap_or(text.len());
            let mut raw = text[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ']']);
            if raw.ends_with(')') && !raw.contains('(') {
                raw = &raw[..raw.len() - 1];
            }
            self.add(
                raw,
                Style {
                    link: web_link(raw),
                    ..self.style.clone()
                },
            );
            text = &text[raw.len()..];
        }
        self.add(text, self.style.clone());
    }
    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                self.flush();
                self.row.kind = Kind::Heading(level as usize);
            }
            Tag::CodeBlock(_) => {
                self.flush();
                self.row.kind = Kind::Code;
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quote += 1;
            }
            Tag::List(start) => {
                self.flush();
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush();
                self.row.bullet = Some(if let Some(Some(no)) = self.lists.last_mut() {
                    let s = format!("{no}.");
                    *no = no.saturating_add(1);
                    s
                } else {
                    "•".into()
                });
            }
            Tag::TableHead | Tag::TableRow => {
                self.flush();
                self.row.kind = Kind::Table(matches!(tag, Tag::TableHead));
            }
            Tag::TableCell => self.row.cells.push(vec![]),
            Tag::Strong
            | Tag::Emphasis
            | Tag::Strikethrough
            | Tag::Link { .. }
            | Tag::Image { .. } => {
                self.stack.push(self.style.clone());
                match tag {
                    Tag::Strong => self.style.bold = true,
                    Tag::Emphasis => self.style.em = true,
                    Tag::Strikethrough => self.style.strike = true,
                    Tag::Link { dest_url, .. } => self.style.link = web_link(&dest_url),
                    Tag::Image { .. } => {
                        self.style.em = true;
                        self.add("图片 · ", self.style.clone());
                    }
                    _ => unreachable!(),
                }
            }
            _ => {}
        }
    }
    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_)
            | TagEnd::Paragraph
            | TagEnd::Item
            | TagEnd::CodeBlock
            | TagEnd::TableRow
            | TagEnd::TableHead
            | TagEnd::HtmlBlock => self.flush(),
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quote = self.quote.saturating_sub(1);
            }
            TagEnd::Strong
            | TagEnd::Emphasis
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => self.style = self.stack.pop().unwrap_or_default(),
            _ => {}
        }
    }
}

impl Document {
    /// 预览设置字节和事件上限，原始工作流与编辑器保留完整内容。普通 Note 不解释 Markdown。
    pub fn parse(source: &str, markdown: bool) -> Self {
        let mut b = Builder::default();
        let n = source.floor_char_boundary(64 * 1024);
        let mut truncated = source.len() > n;
        let text = &source[..n];
        if !markdown {
            b.add(text, Style::default());
        } else {
            let options =
                Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
            for (i, event) in Parser::new_ext(text, options).enumerate() {
                if i >= 8192 {
                    truncated = true;
                    break;
                }
                match event {
                    Event::Start(t) => b.start(t),
                    Event::End(t) => b.end(t),
                    Event::Text(s) => b.text(&s),
                    Event::Code(s) => b.add(
                        &s,
                        Style {
                            code: true,
                            ..b.style.clone()
                        },
                    ),
                    Event::HardBreak => b.add("\n", b.style.clone()),
                    Event::SoftBreak => b.add(" ", b.style.clone()),
                    Event::Rule => {
                        b.flush();
                        b.row.kind = Kind::Rule;
                        b.flush();
                    }
                    Event::TaskListMarker(done) => {
                        b.row.bullet = Some(if done { "☑" } else { "☐" }.into())
                    }
                    Event::Html(s) | Event::InlineHtml(s) => {
                        if matches!(
                            s.trim().to_ascii_lowercase().as_str(),
                            "<br>" | "<br/>" | "<br />"
                        ) {
                            b.add("\n", b.style.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        b.flush();
        if truncated {
            b.add("… 预览已截断，点击编辑可查看全文", Style::default());
            b.flush();
        }
        b.doc
    }
}

/// 便签只改变可见排版，避免代码块中的 URL、纯文本标签或坏链接变成可执行操作。
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notes_semantics_and_plain_text() {
        let source = "# 标题\n\n> **正文**和 *强调*\n\n- [x] 完成\n- [ ] 待办\n\n|宽|高|\n|--|--|\n|768|512|\n\n~~~text\nhttps://example.org/\n~~~";
        let doc = Document::parse(source, true);
        let rows = &doc.blocks;
        assert_eq!(rows.len(), 7);
        assert!(rows[0].kind == Kind::Heading(1));
        assert_eq!(rows[1].quote, 1);
        assert!(
            rows[1].cells[0]
                .iter()
                .any(|r| r.style.bold && r.text == "正文")
        );
        assert!(
            rows[1].cells[0]
                .iter()
                .any(|r| r.style.em && r.text == "强调")
        );
        assert_eq!(rows[2].bullet.as_deref(), Some("☑"));
        assert_eq!(rows[3].bullet.as_deref(), Some("☐"));
        assert!(rows[4].kind == Kind::Table(true));
        assert_eq!(rows[5].cells[1][0].text, "512");
        assert!(rows[6].kind == Kind::Code && rows[6].cells[0][0].style.link.is_none());
        let plain = Document::parse(source, false);
        assert_eq!(plain.blocks[0].cells[0][0].text, source);
    }

    #[test]
    fn notes_bounded_unicode_and_links() {
        let s = "汉".repeat(24000);
        let doc = Document::parse(&s, false);
        assert_eq!(doc.blocks.len(), 2);
        assert!(s.starts_with(&doc.blocks[0].cells[0][0].text));
        let urls = Document::parse(
            "点[说明](https://example.org/guide) 或 https://example.org/faq。\n\n![图](https://example.org/remote.png)\n\n[坏](javascript:alert)\n\n`https://example.org/code`",
            true,
        );
        let links = urls
            .blocks
            .iter()
            .flat_map(|b| b.cells.iter().flatten())
            .filter_map(|r| r.style.link.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(
            links,
            ["https://example.org/guide", "https://example.org/faq"]
        );
        for raw in [
            "file:///test.png",
            "https://foo@example.org",
            "javascript:alert",
            "data:text/plain,x",
            "/path",
            "https://site.org/\n",
        ] {
            assert!(web_link(raw).is_none());
        }
    }
}
