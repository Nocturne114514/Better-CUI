//! LiteGraph 把配色直接保存在节点和分组中。读取颜色只影响显示，
//! 原始 CSS 拼写、扩展字段和大小写在用户主动换色之前都不改写。
use super::*;
use anyhow::{Result, ensure};
use serde_json::json;

/// 只接收有限数字。百分数、负值和超界分量按浏览器颜色通道截断，
/// 遇到缺少分量、混用分隔符或无效单位时整色回退，不能只取合法前缀。
fn channel(value: &str, alpha: bool) -> Option<u8> {
    let value = value.trim();
    let (n, top) = if let Some(percent) = value.strip_suffix('%') {
        (percent, 100.)
    } else {
        (value, if alpha { 1. } else { 255. })
    };
    let n = n.parse::<f64>().ok()?;
    n.is_finite()
        .then(|| ((n / top).clamp(0., 1.) * 255.).round() as u8)
}

pub(crate) fn parse_color(s: &str) -> Option<C> {
    let s = s.trim();
    if s.starts_with('#') {
        return C::from_hex(s).ok();
    }
    if s.eq_ignore_ascii_case("transparent") {
        return Some(C::TRANSPARENT);
    }
    let (func, args) = s.strip_suffix(')')?.split_once('(')?;
    if !(func.eq_ignore_ascii_case("rgba") || func.eq_ignore_ascii_case("rgb")) {
        return None;
    }
    // CSS 旧写法以逗号分隔，空格写法使用斜线引入透明度。
    let (rgb, a) = if args.contains(',') {
        let mut parts = args.split(',');
        let rgb = [parts.next()?, parts.next()?, parts.next()?];
        let a = parts.next();
        if parts.next().is_some() {
            return None;
        }
        (rgb, a)
    } else {
        let (colors, a) = args
            .split_once('/')
            .map_or((args, None), |(c, a)| (c, Some(a)));
        let mut parts = colors.split_ascii_whitespace();
        let rgb = [parts.next()?, parts.next()?, parts.next()?];
        if parts.next().is_some() {
            return None;
        }
        (rgb, a)
    };
    Some(C::from_rgba_unmultiplied(
        channel(rgb[0], false)?,
        channel(rgb[1], false)?,
        channel(rgb[2], false)?,
        channel(a.unwrap_or("1"), true)?,
    ))
}

/// 同一预设对节点和分组使用不同通道。保存原版的短十六进制字符串，
/// 使浏览器按字符串识别当前所选的预设。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub(crate) id: &'static str,
    label: &'static str,
    header: &'static str,
    body: &'static str,
    group: &'static str,
}

const fn preset(
    id: &'static str,
    label: &'static str,
    header: &'static str,
    body: &'static str,
    group: &'static str,
) -> Preset {
    Preset {
        id,
        label,
        header,
        body,
        group,
    }
}

pub(crate) const PALETTE: [Preset; 10] = [
    preset("red", "红色", "#322", "#533", "#A88"),
    preset("brown", "棕色", "#332922", "#593930", "#b06634"),
    preset("green", "绿色", "#232", "#353", "#8A8"),
    preset("blue", "蓝色", "#223", "#335", "#88A"),
    preset("pale_blue", "浅蓝色", "#2a363b", "#3f5159", "#3f789e"),
    preset("cyan", "青色", "#233", "#355", "#8AA"),
    preset("purple", "紫色", "#323", "#535", "#a1309b"),
    preset("yellow", "黄色", "#432", "#653", "#b58b2a"),
    preset("black", "黑色", "#222", "#000", "#444"),
    preset("default", "恢复默认颜色", "", "", ""),
];

impl Preset {
    pub(crate) fn label(self) -> &'static str {
        self.label
    }

    fn fields(self, group: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
        [
            ("color", if group { self.group } else { self.header }),
            ("bgcolor", self.body),
        ]
        .into_iter()
        .take(if group { 1 } else { 2 })
    }

    fn matches(self, item: &V, group: bool) -> bool {
        self.fields(group).all(|(key, value)| {
            if value.is_empty() {
                item.get(key).is_none()
            } else {
                item[key] == value
            }
        })
    }

    /// 验证完整选区后才创建撤销点。分组只写自身，不能修改框内节点或
    /// 删除扩展给分组附带的 bgcolor。恢复默认时删除对应键而非写入 null。
    pub(crate) fn plan(self, g: &V, nodes: &[usize], group: Option<usize>) -> Result<Change> {
        let grouped = group.is_some();
        ensure!(grouped == nodes.is_empty(), "请选择节点或单个分组");
        let field = if grouped { "groups" } else { "nodes" };
        let ids = group.as_slice();
        let mut changed = vec![];
        for &i in if grouped { ids } else { nodes } {
            let item = &g[field][i];
            ensure!(item.is_object(), "选区已失效");
            if !self.matches(item, grouped) {
                changed.push(i);
            }
        }
        Ok(Change {
            preset: self,
            field,
            changed,
        })
    }
}

pub(crate) struct Change {
    preset: Preset,
    field: &'static str,
    changed: Vec<usize>,
}

impl Change {
    pub(crate) fn len(&self) -> usize {
        self.changed.len()
    }

    pub(crate) fn apply(self, g: &mut V) {
        for i in self.changed {
            let item = g[self.field][i].as_object_mut().unwrap();
            for (key, value) in self.preset.fields(self.field == "groups") {
                if value.is_empty() {
                    item.remove(key);
                } else {
                    item.insert(key.into(), json!(value));
                }
            }
        }
    }
}

/// 同色选区显示勾选，混色不推断单一预设。色块显示实际节点的两种颜色。
pub(super) fn menu(ui: &mut Ui, g: &V, nodes: &[usize], group: Option<usize>) -> Option<Preset> {
    let mut chosen = None;
    ui.menu_button(
        if group.is_some() {
            "分组颜色"
        } else {
            "节点颜色"
        },
        |ui| {
            for tone in PALETTE {
                let selected = group.map_or_else(
                    || nodes.iter().all(|&i| tone.matches(&g["nodes"][i], false)),
                    |i| tone.matches(&g["groups"][i], true),
                );
                if tone.header.is_empty() {
                    ui.separator();
                }
                let button =
                    egui::Button::selectable(selected, tone.label).min_size(vec2(148., 24.));
                let response = ui.add(button);
                if !tone.header.is_empty() {
                    let rect = Rect::from_center_size(
                        response.rect.right_center() - vec2(20., 0.),
                        vec2(26., 15.),
                    );
                    let p = ui.painter();
                    if group.is_some() {
                        p.rect_filled(rect, 2, color(tone.group, DIM));
                    } else {
                        p.rect_filled(rect, 2, color(tone.body, DIM));
                        p.rect_filled(
                            Rect::from_min_max(rect.min, rect.right_center()),
                            1,
                            color(tone.header, DIM),
                        );
                    }
                    p.rect_stroke(rect, 2, (1., C::from_white_alpha(85)), StrokeKind::Inside);
                }
                if response.on_hover_text(tone.id).clicked() {
                    chosen = Some(tone);
                    ui.close();
                }
            }
        },
    );
    chosen
}

/// 在深色分组上提升标题亮度，按原版阈值保留色相，避免暗色文字被背景吞没。
pub(crate) fn group_title(c: C) -> C {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let luma = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
    if luma >= 80. {
        return c;
    }
    let factor = (130. - luma) / (255. - luma);
    let lift = |v| (f64::from(v) + f64::from(255 - v) * factor).round() as u8;
    C::from_rgb(lift(r), lift(g), lift(b))
}
