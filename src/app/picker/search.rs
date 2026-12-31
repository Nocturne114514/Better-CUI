//! 节点搜索的文字匹配和排序。执行图保持原始类名，显示名和别名只作搜索索引。
//! 输入输出等筛选条件在外层判断，避免错拼的类型与其他端口意外接线。
use std::cmp::Reverse;

#[derive(Default)]
pub(super) struct Names {
    fields: Vec<Field>,
    deprecated: bool,
}

struct Field {
    text: String,
    len: usize,
    words: Vec<String>,
    norm: f64,
}

impl Field {
    fn new(raw: &str, title: bool) -> Self {
        let mut words = Vec::new();
        // 在转小写前拆分 CLIPTextEncode 等名字，保留连续大写的缩写。
        if title {
            let mut word = String::new();
            let mut iter = raw.chars().peekable();
            let mut prev = ' ';
            while let Some(c) = iter.next() {
                let boundary = c.is_ascii_uppercase()
                    && (prev.is_ascii_lowercase()
                        || iter.peek().is_some_and(char::is_ascii_lowercase))
                    || (c.is_ascii_alphanumeric() || c == '_')
                        != (prev.is_ascii_alphanumeric() || prev == '_');
                if (boundary || c == ' ') && !word.is_empty() {
                    words.push(word.to_lowercase());
                    word.clear();
                }
                if c != ' ' {
                    word.push(c);
                }
                prev = c;
            }
            if !word.is_empty() {
                words.push(word.to_lowercase());
            }
        }
        let text = raw.to_lowercase();
        let len = text.encode_utf16().count();
        let count = text.split_ascii_whitespace().count().max(1);
        Self {
            text,
            len,
            words,
            norm: (1000. / (count as f64).sqrt()).round() / 1000.,
        }
    }

    /// 返回主级别、两倍的位置/跨度代价和标题长度。别名只参与匹配和相似度，
    /// 避免高频别名挡住用户实际输入的类名或画布标题。
    fn order(&self, q: &Query) -> (u8, usize, usize) {
        if self.text == q.raw {
            return (0, 0, 0);
        }
        if self.text.starts_with(&q.raw) {
            return (1, 0, self.len);
        }
        if let Some(pos) = self.text.find(&q.raw) {
            let whole = self.words.contains(&q.raw);
            return (
                if whole { 2 } else { 3 },
                2 * self.text[..pos].encode_utf16().count() + self.len,
                self.len,
            );
        }
        if q.plain && q.pieces.len() > 1 {
            for mode in [4, 5] {
                let mut lo = usize::MAX;
                let mut hi = 0;
                let mut complete = true;
                for piece in &q.pieces {
                    let bounds = if mode == 4 {
                        self.words.iter().position(|w| w == piece).map(|i| (i, i))
                    } else {
                        self.text.find(piece).map(|pos| {
                            let i = self.text[..pos].encode_utf16().count();
                            (i, i + piece.encode_utf16().count())
                        })
                    };
                    let Some((a, b)) = bounds else {
                        complete = false;
                        break;
                    };
                    lo = lo.min(a);
                    hi = hi.max(b);
                }
                if complete {
                    return (mode, 2 * (hi - lo) + hi + self.len, self.len);
                }
            }
        }
        (9, 0, 0)
    }
}

#[derive(PartialEq)]
enum Mode {
    Fuzzy,
    Equals,
    Prefix,
    Suffix,
    Contains,
}
struct Term {
    needle: String,
    chars: Vec<char>,
    mode: Mode,
    negative: bool,
}

impl Term {
    fn new(raw: &str) -> Self {
        let (negative, body) = raw
            .strip_prefix('!')
            .filter(|v| !v.is_empty())
            .map_or((false, raw), |v| (true, v));
        let (mode, needle) = if let Some(v) = body.strip_prefix('^') {
            (Mode::Prefix, v)
        } else if let Some(v) = body.strip_suffix('$') {
            (Mode::Suffix, v)
        } else if let Some(v) = body.strip_prefix('=') {
            (Mode::Equals, v)
        } else if let Some(v) = body.strip_prefix('\'') {
            (Mode::Contains, v)
        } else if negative {
            (Mode::Contains, body)
        } else {
            (Mode::Fuzzy, body)
        };
        let (mode, needle) = if needle.is_empty() {
            (Mode::Fuzzy, body)
        } else {
            (mode, needle)
        };
        Self {
            mode,
            negative,
            needle: needle.to_owned(),
            chars: needle.chars().take(MAX + 1).collect(),
        }
    }
    fn score(&self, text: &str) -> Option<f64> {
        let ok = match self.mode {
            Mode::Equals => text == self.needle,
            Mode::Prefix => text.starts_with(&self.needle),
            Mode::Suffix => text.ends_with(&self.needle),
            Mode::Contains => text.contains(&self.needle),
            Mode::Fuzzy => return self.fuzzy(text),
        };
        (ok != self.negative).then_some(0.)
    }
    /// 对每个允许的编辑次数，求最靠前的合法起点。短词不纠错，超长粘贴
    /// 仅做包含检索。距离项将起点限制在前 30 个字符，无需扫描任意长的后缀。
    fn fuzzy(&self, text: &str) -> Option<f64> {
        if self.needle == text {
            return Some(0.);
        }
        let n = self.chars.len();
        let exact = text.find(&self.needle).map(|i| text[..i].chars().count());
        if exact == Some(0) {
            return Some(0.001);
        }
        if !(4..=MAX).contains(&n) {
            return exact.filter(|&pos| pos <= 30).map(|pos| pos as f64 / 100.);
        }
        // 完整匹配的偏移代价比一次增删还低时，后续轮数不可能参与排序。
        if let Some(at) = exact
            && at * n < 100
        {
            return (at <= 30).then_some(at as f64 / 100.);
        }
        if text.len() * 10 < n * 7 {
            return None;
        }
        let limit = n * 3 / 10;
        let mut first = [usize::MAX; MAX + 1];
        let mut col = [0u8; MAX + 1];
        for (i, x) in col[..=n].iter_mut().enumerate() {
            *x = i as u8;
        }
        // 逆向动态规划的首列始终是零，即允许匹配在任意位置结束。
        // 一次迭代得到当前起点对应的最小编辑数，更靠前的起点覆盖更靠后的。
        let end = text
            .char_indices()
            .nth(30 + n + limit)
            .map_or(text.len(), |(i, _)| i);
        let part = &text[..end];
        let length = part.chars().count();
        for (start, c) in (0..length).rev().zip(part.chars().rev()) {
            let mut prev = 0;
            for (i, &letter) in self.chars.iter().rev().enumerate() {
                let old = col[i + 1];
                col[i + 1] = (old.min(col[i]) + 1).min(prev + u8::from(c != letter));
                prev = old;
            }
            first[col[n] as usize] = start;
        }
        // 原版按当前最优代价决定是否再允许一次编辑。能否入选取决于最优值，
        // 同分时的排序则采用最后一轮找到的位置。两次浮点除法保留 0.3 的边界。
        let mut bound = 0.3;
        let mut accepted = false;
        let mut rank = 1.;
        let mut at = usize::MAX;
        for (edits, &start) in first[..=limit].iter().enumerate() {
            let base = edits as f64 / n as f64;
            if base > bound {
                break;
            }
            at = at.min(start);
            // 每次提高编辑预算时可搜索的起点范围会缩短。只在容许范围外
            // 额外看一个词长，防止很远的精确命中被更晚轮次的弱匹配重新降级。
            if at == usize::MAX || (at >= n && base + (at + 1 - n) as f64 / 100. > bound) {
                continue;
            }
            rank = base + at as f64 / 100.;
            if rank <= bound {
                bound = rank;
                accepted = true;
            }
        }
        accepted.then_some(rank)
    }
}
const MAX: usize = 48;

/// 引号内的空格属于同一搜索词。竖线分隔备选组，每组内的词必须在同一字段匹配。
pub(super) struct Query {
    raw: String,
    len: usize,
    groups: Vec<Vec<Term>>,
    pieces: Vec<String>,
    plain: bool,
    pub facets: Vec<(char, String)>,
}
impl Query {
    pub fn empty(&self) -> bool {
        self.raw.is_empty()
    }
    pub fn new(input: &str) -> Self {
        let mut facets = vec![];
        let mut pieces = vec![];
        let mut in_phrase = false;
        for part in input.split_whitespace() {
            if !in_phrase
                && let Some((key @ ("i" | "o" | "c" | "s"), val)) =
                    part.split_once(':').filter(|(_, v)| !v.is_empty())
            {
                facets.push((key.as_bytes()[0] as char, val.to_owned()));
            } else {
                in_phrase ^= part.matches('"').count() % 2 == 1;
                pieces.push(part.to_owned());
            }
        }
        let raw = pieces.join(" ");
        let len = raw.encode_utf16().count();
        let mut groups = vec![];
        let mut group = vec![];
        let mut buf = String::new();
        let mut quoted = false;
        let mut plain = true;
        for c in raw.chars().chain(['|']) {
            if c == '"' {
                quoted = !quoted;
            } else if !quoted && matches!(c, ' ' | '|') {
                if !buf.is_empty() {
                    let term = Term::new(&buf);
                    plain &= term.mode == Mode::Fuzzy;
                    group.push(term);
                    buf.clear();
                }
                if c == '|' && !group.is_empty() {
                    groups.push(std::mem::take(&mut group));
                }
            } else {
                buf.push(c);
            }
        }
        if quoted || (!raw.is_empty() && groups.is_empty()) {
            groups = vec![vec![Term::new(&raw)]];
        }
        plain &= !raw.contains(['|', '"']);
        Self {
            raw,
            len,
            groups,
            pieces,
            plain,
            facets,
        }
    }
}

// 权重和相似度都为非负有限值。按其浮点位模式比较可保留排序精度和全序。
// 末尾仍由目录序号打破平局，保证同一类的多个端口保持后端顺序。
pub(super) type Score = (u8, Reverse<u64>, usize, usize, u64);
impl Names {
    pub fn new(class: &str, title: &str, aliases: &[String]) -> Self {
        let mut fields = vec![Field::new(class, true), Field::new(title, true)];
        let deprecated = fields.iter().any(|f| f.text.contains("deprecated"));
        fields.extend(aliases.iter().map(|s| Field::new(s, false)));
        Self { fields, deprecated }
    }
    pub fn rank(&self, q: &Query, keywords: Option<&str>, frequency: f64) -> Option<Score> {
        let weight = Reverse(frequency.to_bits());
        if q.raw.is_empty() {
            let length = self.fields[0].len.min(self.fields[1].len);
            return Some((1 + 5 * u8::from(self.deprecated), weight, 0, length, 0));
        }
        // 插件可能把竖线、引号或感叹号写入类名，完整输入时应仍能直接选中。
        if self.fields[0].text == q.raw {
            return Some((0, weight, 0, 0, 0));
        }
        let mut score = 1.;
        let mut matched = false;
        for field in &self.fields {
            for group in &q.groups {
                let Some(cost) = group
                    .iter()
                    .try_fold(0., |sum, t| Some(sum + t.score(&field.text)?))
                else {
                    continue;
                };
                matched = true;
                let part = (cost / group.len() as f64).max(f64::EPSILON);
                score *= part.powf(field.norm);
                break;
            }
        }
        if !matched {
            // 兼容 Better-CUI 额外的端口名、英文后端标题、模块和分类的组合检索。
            // 不让这些命中遮住原版能搜到的节点，也不对命令表达式做宽松回退。
            let keywords = keywords?;
            return (q.plain && q.pieces.iter().all(|w| keywords.contains(w)))
                .then_some((20, weight, 0, 0, 0));
        }
        let (mut level, pos, size, distance) = self.fields[..2]
            .iter()
            .map(|f| {
                let (level, pos, size) = f.order(q);
                let penalty = 0.2 * (1. - f.len.min(q.len) as f64 / f.len.max(q.len) as f64);
                (level, pos, size, (score + penalty).to_bits())
            })
            .min()?;
        if self.deprecated && level > 0 {
            level += 5;
        }
        Some((level, weight, pos, size, distance))
    }
}
