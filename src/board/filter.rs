//! 与插件的 filter_data 互通。工作流保存本地时间，发给后端的标签
//! 使用 UTC 日历日。只在明确编辑时重写三个已知字段，保留扩展属性。
use anyhow::{Context, Result, ensure};
use jiff::{civil::DateTime, tz::TimeZone};
use serde_json::{Value as V, json};

#[derive(Clone, Default, PartialEq)]
pub(super) enum Filter {
    #[default]
    All,
    Page(String),
    Dates(String, String),
    Unknown,
}

impl Filter {
    pub fn read(raw: &V) -> Self {
        let Ok(v) = object(raw) else {
            return Self::Unknown;
        };
        let time = |key: &str| match &v[key] {
            V::Null => Some(""),
            V::String(s) => Some(s.as_str()),
            _ => None,
        };
        let (Some(a), Some(b)) = (time("startTime"), time("endTime")) else {
            return Self::Unknown;
        };
        if a.is_empty() && b.is_empty() {
            return match &v["startPage"] {
                V::Null => Self::All,
                page if page.is_u64() => Self::Page(page.to_string()),
                _ => Self::Unknown,
            };
        }
        if !v["startPage"].is_null() {
            return Self::Unknown;
        }
        Self::Dates(a.into(), b.into())
    }

    /// 仅在搜索和写回时使用系统时区，避免在每次重绘时都查询时区数据。
    pub fn search(&self) -> Result<(u32, Option<String>)> {
        match self {
            Self::All => Ok((1, None)),
            // 原版清空页码后恢复为不限页码，非空的 0 仍是输入错误。
            Self::Page(page) if page.trim().is_empty() => Ok((1, None)),
            Self::Page(page) => {
                let n = page.trim().parse::<u32>().context("起始页必须是正整数")?;
                ensure!(n > 0, "起始页必须大于零");
                Ok((n, None))
            }
            Self::Dates(a, b) if a.trim().is_empty() && b.trim().is_empty() => Ok((1, None)),
            Self::Dates(a, b) => {
                let zone = TimeZone::try_system().context("无法读取本机时区")?;
                Ok((1, dates(a, b, &zone)?))
            }
            Self::Unknown => anyhow::bail!("筛选格式无法识别，请先选择筛选方式"),
        }
    }

    pub fn write(&self, raw: &mut V) -> Result<()> {
        let (page, _) = self.search()?;
        let mut v = object(raw)?;
        let mut fields = [V::Null, V::Null, V::Null];
        match self {
            Self::Dates(a, b) => {
                for (slot, value) in fields.iter_mut().zip([a, b]) {
                    if !value.trim().is_empty() {
                        *slot = V::String(value.trim().replace(' ', "T"));
                    }
                }
            }
            Self::Page(input) if !input.trim().is_empty() => fields[2] = json!(page),
            _ => {}
        }
        for (k, value) in ["startTime", "endTime", "startPage"]
            .into_iter()
            .zip(fields)
        {
            v[k] = value;
        }
        *raw = V::String(v.to_string());
        Ok(())
    }

    pub fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("筛选");
            if ui
                .selectable_label(matches!(self, Self::All), "不限")
                .clicked()
            {
                *self = Self::All;
            }
            if ui
                .selectable_label(matches!(self, Self::Page(_)), "起始页")
                .clicked()
                && !matches!(self, Self::Page(_))
            {
                *self = Self::Page(String::new());
            }
            if ui
                .selectable_label(matches!(self, Self::Dates(..)), "时间范围")
                .clicked()
                && !matches!(self, Self::Dates(..))
            {
                *self = Self::Dates(String::new(), String::new());
            }
            ui.separator();
            match self {
                Self::All => {
                    ui.weak("从第 1 页开始");
                }
                Self::Page(p) => {
                    ui.add(
                        egui::TextEdit::singleline(p)
                            .hint_text("页码")
                            .desired_width(96.)
                            .char_limit(10),
                    );
                }
                Self::Dates(a, b) => {
                    ui.label("本地时间");
                    for (label, t) in [("开始时间", a), ("结束时间", b)] {
                        ui.add(
                            egui::TextEdit::singleline(t)
                                .hint_text(label)
                                .desired_width(158.)
                                .char_limit(19),
                        )
                        .on_hover_text("例如 2026-01-01 08:30，可留空。搜索时按 UTC 日期筛选。");
                    }
                    ui.weak("按 UTC 日期查询");
                }
                Self::Unknown => {
                    ui.colored_label(egui::Color32::LIGHT_YELLOW, "无法读取已有筛选，原值已保留");
                }
            }
        });
    }
}

fn object(raw: &V) -> Result<V> {
    let s = raw.as_str().context("原筛选不是文本，未覆盖")?;
    if s.trim().is_empty() {
        return Ok(json!({}));
    }
    let v: V = serde_json::from_str(s).context("原筛选 JSON 无效，未覆盖")?;
    ensure!(v.is_object(), "原筛选不是对象，未覆盖");
    Ok(v)
}

/// 原版先比较完整时刻，再截取 ISO 日期。跨午夜、闰日及夏令时
/// 切换都不能靠减去当前时区偏移量来推算。
fn dates(a: &str, b: &str, zone: &TimeZone) -> Result<Option<String>> {
    let parse = |s: &str| -> Result<Option<jiff::Timestamp>> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        ensure!(
            s.is_ascii()
                && matches!(s.len(), 16 | 19)
                && matches!(s.as_bytes()[10], b' ' | b'T')
                && s.as_bytes()[13] == b':'
                && (s.len() == 16 || s.as_bytes()[16] == b':'),
            "请输入本地时间，例如 2026-01-01 08:30"
        );
        let dt = s.parse::<DateTime>().context("日期或时刻无效")?;
        ensure!(dt.year() > 0, "年份必须大于零");
        Ok(Some(dt.to_zoned(zone.clone())?.timestamp()))
    };
    let (start, end) = (parse(a)?, parse(b)?);
    ensure!(
        !matches!((start,end),(Some(x),Some(y)) if x>y),
        "开始时间不能晚于结束时间"
    );
    let date = |t: Option<jiff::Timestamp>| {
        t.map(|ts| ts.to_zoned(TimeZone::UTC).date().to_string())
            .unwrap_or_default()
    };
    Ok((start.is_some() || end.is_some()).then(|| format!("date:{}..{}", date(start), date(end))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_filter_timezones_and_invalid_dates() -> Result<()> {
        // 固定时区独立校验跨日；测试机未必与保存工作流的机器位于同一时区。
        let tz = TimeZone::fixed(jiff::tz::offset(8));
        assert_eq!(
            dates("2024-03-01 01:00", "2024-03-01T09:30", &tz)?.as_deref(),
            Some("date:2024-02-29..2024-03-01")
        );
        assert_eq!(
            dates("", "2024-01-01T00:00", &tz)?.as_deref(),
            Some("date:..2023-12-31")
        );
        assert!(dates("2025-02-29T00:00", "", &tz).is_err());
        assert!(dates("2024-03-01T09:30", "2024-03-01T09:00", &tz).is_err());
        assert!(dates("2024-03-01T09:00Z", "", &tz).is_err());
        for page in ["0", "-5", "4294967296", "1.5"] {
            assert!(Filter::Page(page.into()).search().is_err());
        }
        let mut cleared = json!(r#"{"startPage":23,"extension":7}"#);
        Filter::Page(String::new()).write(&mut cleared)?;
        assert!(Filter::read(&cleared) == Filter::All);
        let mut bad = json!("{invalid");
        assert!(Filter::All.write(&mut bad).is_err());
        assert_eq!(bad, "{invalid");
        Ok(())
    }
}
