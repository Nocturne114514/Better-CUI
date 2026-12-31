//! 对原有时间线做局部编辑。未取得定制插件的分段语法，续行只用于展示与
//! 显式的块操作。原文始终留在编辑器中，单纯改时间不会改写任何提示词。
use super::*;

/// 不把空行、常见注释或另一个时间标记纳入当前段。分隔符后的独立文字
/// 保持原位；尤其不能在删除最后一个时段时把文件尾的备注一起删掉。
pub(super) fn continues(line: &str) -> bool {
    let s = line.trim_start();
    !s.is_empty() && !s.starts_with(['#', ';']) && !s.starts_with("//") && range_parts(s).is_none()
}

/// 优先沿用相邻行的行尾格式。无末尾换行的文件从上文获取惯用格式。
fn newline(s: &str, at: usize) -> &'static str {
    let pos = s[at..]
        .find('\n')
        .map(|i| at + i)
        .or_else(|| s[..at].rfind('\n'));
    if pos.is_some_and(|i| s[..i].ends_with('\r')) {
        "\r\n"
    } else {
        "\n"
    }
}

impl Cue {
    /// egui 中统一显示 LF，写回时按原行恢复 CRLF/LF。未触及的正文直接复用
    /// 原始切片，保留行尾空格、混合换行和行首缩进。新行不能悄悄成为另一时段。
    pub(super) fn encode(&self, raw: &str) -> Result<Option<String>> {
        let old = &raw[self.source[2].clone()];
        if self.body == old || self.body == old.replace("\r\n", "\n") {
            return Ok(None);
        }
        ensure!(self.body.len() <= LIMIT, "时段正文过长");
        let body = self.body.replace("\r\n", "\n");
        ensure!(!body.contains('\r'), "正文中包含单独的回车，请使用文本编辑");
        let mut parts = body.split('\n');
        let mut result = parts.next().unwrap_or_default().to_string();
        let mut prev = old.split_inclusive('\n');
        let fallback = newline(raw, self.block.start);
        for line in parts {
            ensure!(
                continues(line),
                "续行不能留空、以注释开头或另起时段。可点「新增时段」或在属性里编辑原文。"
            );
            result.push_str(match prev.next() {
                Some(s) if s.ends_with("\r\n") => "\r\n",
                Some(s) if s.ends_with('\n') => "\n",
                _ => fallback,
            });
            result.push_str(line);
        }
        Ok(Some(result))
    }

    /// 克隆完整段时只动两个时间数字，其余标点、缩进、续行和秒数精度保持原样。
    fn retimed(&self, raw: &str, times: [f64; 2]) -> String {
        let mut block = raw[self.block.clone()].to_string();
        for i in [1, 0] {
            if times[i] != self.times[i] {
                let span = &self.source[i];
                block.replace_range(
                    span.start - self.block.start..span.end - self.block.start,
                    &times[i].to_string(),
                );
            }
        }
        block
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Add,
    Duplicate,
    Split,
    Delete,
}

impl Editor {
    /// 先落实尚未应用的时间和正文，再重建字节索引。所有检查都在临时字符串上
    /// 进行，失败时选中段、尚未提交的输入、用户文档与撤销栈均不变。
    pub(super) fn restructure(&mut self, action: Action) -> Result<()> {
        ensure!(self.drag.is_none() && self.ready(), "请先检查起止时间");
        let mut draft = self.render()?;
        let rows = parse_rows(&draft)?;
        ensure!(
            rows.len() == self.rows.len(),
            "段落发生变化，请在属性里核对原文"
        );
        let old = rows.len();
        ensure!(
            action == Action::Delete || old < MAX_ROWS,
            "最多支持 256 个时段"
        );
        let mut select = self.active;
        if old == 0 {
            ensure!(action == Action::Add, "请先新增时段");
            let eol = newline(&draft, draft.len());
            let terminated = draft.ends_with('\n');
            if !draft.is_empty() && !terminated {
                draft.push_str(eol);
            }
            draft.push_str("0-2: ");
            if terminated {
                draft.push_str(eol);
            }
        } else {
            let row = &rows[self.active];
            let eol = newline(&draft, row.block.start);
            let [a, b] = row.times;
            if action == Action::Delete {
                let mut range = row.block.clone();
                let suffix = &draft[range.end..];
                if suffix.starts_with("\r\n") {
                    range.end += 2;
                } else if suffix.starts_with('\n') {
                    range.end += 1;
                } else if self.active > 0 {
                    // 末段没有终止符时，仅移除它与紧邻时段间的分隔。独立注释、
                    // 空行和文件头保留自己的行尾，不属于被删的时段。
                    let prev = rows[self.active - 1].block.end;
                    if matches!(&draft[prev..range.start], "\r\n" | "\n") {
                        range.start = prev;
                    }
                }
                draft.replace_range(range, "");
                select = select.min(old.saturating_sub(2));
            } else {
                let replacement = match action {
                    Action::Add => {
                        let end = (b + 2.).min(MAX_SECONDS);
                        ensure!(end > b, "到达时间上限，无法在本段后新增");
                        format!("{}{eol}{b}-{end}: ", &draft[row.block.clone()])
                    }
                    Action::Duplicate => {
                        let end = b + (b - a);
                        ensure!(end > b && end <= MAX_SECONDS, "复制后的时段超出时间范围");
                        format!(
                            "{}{eol}{}",
                            &draft[row.block.clone()],
                            row.retimed(&draft, [b, end])
                        )
                    }
                    Action::Split => {
                        let mid = a.midpoint(b);
                        ensure!(mid > a && mid < b, "该时段太短，无法从中点拆分");
                        format!(
                            "{}{eol}{}",
                            row.retimed(&draft, [a, mid]),
                            row.retimed(&draft, [mid, b])
                        )
                    }
                    Action::Delete => unreachable!(),
                };
                draft.replace_range(row.block.clone(), &replacement);
                select += 1;
            }
        }
        let next = parse_rows(&draft)?;
        let expected = if action == Action::Delete {
            old - 1
        } else {
            old + 1
        };
        ensure!(next.len() == expected, "无法确认新时段的范围，未改动草稿");
        self.raw = draft;
        self.rows = next;
        self.end = self.rows.iter().map(|r| r.times[1]).fold(1., f64::max) * 1.1;
        self.active = select;
        if !self.rows.is_empty() {
            self.select(select);
        }
        self.reveal = true;
        self.revision += 1;
        self.error = None;
        self.confirm_delete = false;
        Ok(())
    }

    pub(super) fn block_controls(&mut self, ui: &mut Ui) {
        let mut change = None;
        let idle = self.drag.is_none() && self.ready();
        let full = self.rows.len() >= MAX_ROWS;
        ui.horizontal_wrapped(|ui| {
            if self.confirm_delete {
                let cue = &self.rows[self.active];
                ui.colored_label(
                    C::LIGHT_YELLOW,
                    format!(
                        "删除第 {} 行及其 {} 行续文？",
                        cue.line,
                        cue.body.matches('\n').count()
                    ),
                );
                if ui.add_enabled(idle, Button::new("确认删除本段")).clicked() {
                    change = Some(Action::Delete);
                }
                if ui.button("保留本段").clicked() {
                    self.confirm_delete = false;
                }
                return;
            }
            if ui
                .add_enabled(idle && !full, Button::new("新增时段"))
                .on_hover_text("在选中段结束处插入两秒空白时段，后续时段保持原位。")
                .clicked()
            {
                change = Some(Action::Add);
            }
            if !self.rows.is_empty() {
                if ui
                    .add_enabled(idle && !full, Button::new("复制到段尾"))
                    .on_hover_text("从本段的结束时间起复制同样长度的时段和全部正文，允许重叠。")
                    .clicked()
                {
                    change = Some(Action::Duplicate);
                }
                if ui
                    .add_enabled(idle && !full, Button::new("从中点拆分"))
                    .on_hover_text("两段各保留一份完整提示词和续文。")
                    .clicked()
                {
                    change = Some(Action::Split);
                }
                if ui.add_enabled(idle, Button::new("删除时段…")).clicked() {
                    self.confirm_delete = true;
                }
            }
            if full {
                ui.weak("已达 256 段上限");
            }
        });
        if let Some(action) = change
            && let Err(err) = self.restructure(action)
        {
            self.error = Some(err.to_string());
            self.confirm_delete = false;
        }
    }
}
