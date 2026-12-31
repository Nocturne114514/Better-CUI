//! MOSS 合并节点的 CPU 权重预览。计算结果仅用于显示和前端摘要，模型维持在
//! Python 服务。编辑预设不会覆盖用户保存在隐藏控件中的 51 个自定义值。
use crate::{graph::*, prompt};
use egui::{Color32, Painter, Rect, pos2, vec2};
use serde_json::{Value as V, json};
use std::sync::LazyLock;

pub const CLASS: &str = "MOSSMergePreset";
pub const CHART: f32 = 66.;
const OPTIONS: [&str; 4] = ["Base-preserve", "Balanced", "SFT-detail", "Custom"];

/// 51 项按工作流控件顺序保存。中间 42 层对应六段，首尾两组是非层权重。
/// 直接列出插件中两位小数的嵌入和时间系数，避免重复缩放和舍入。
fn preset(i: usize) -> [f64; 51] {
    let (global, block, time, linear, groups) = match i {
        0 => (0.12, 0.10, 0.14, 0.25, [0.08, 0.12, 0.18, 0.28, 0.42, 0.52]),
        1 => (0.20, 0.16, 0.24, 0.35, [0.15, 0.20, 0.30, 0.45, 0.60, 0.72]),
        _ => (0.30, 0.24, 0.36, 0.50, [0.25, 0.32, 0.50, 0.65, 0.80, 0.90]),
    };
    let mut result = [global; 51];
    result[2..5].copy_from_slice(&[block, block, time]);
    result[49] = linear;
    let mut offset = 6;
    for (width, value) in [8, 6, 8, 8, 6, 6].into_iter().zip(groups) {
        result[offset..offset + width].fill(value);
        offset += width;
    }
    result
}

pub static META: LazyLock<V> = LazyLock::new(|| {
    let mut m = json!({"display_name":"MOSS Base+SFT Merge Preset","input":{"required":{
        "base_model":["MODEL",{}],"sft_model":["MODEL",{}],"preset":[OPTIONS,{}],
        "strength":["FLOAT",{"default":1.0,"min":0,"max":1.25,"step":0.01}],
        "merge_info":["STRING",{"default":"","multiline":true}]}},
        "output":["MODEL"],"output_name":["MODEL"]});
    let names = [
        "video_embedder",
        "text_proj",
        "text_block0",
        "text_block1",
        "time",
        "shared",
    ]
    .into_iter()
    .map(String::from)
    .chain((0..42).map(|i| format!("L{i:02}")))
    .chain(
        ["final_norm", "final_linear", "head"]
            .into_iter()
            .map(String::from),
    );
    for (k, v) in names.zip(preset(1)) {
        m["input"]["required"][format!("m_{k}")] =
            json!(["FLOAT",{"default":v,"min":0,"max":1,"step":0.01}]);
    }
    m
});

/// 与浏览器 toFixed(2) 对齐。恰好半分的二进制浮点数只能是奇数个 1/8，
/// 这些点向上舍入，其余让格式化器直接对原始浮点数舍入，避免乘百二次舍入。
fn fixed(v: f64) -> String {
    let eighth = v * 8.;
    if eighth.fract() == 0. && eighth as u32 % 2 == 1 {
        let cents = (eighth as u32 * 25).div_ceil(2);
        format!("{}.{:02}", cents / 100, cents % 100)
    } else {
        format!("{v:.2}")
    }
}

pub struct View {
    pub weights: [f64; 51],
    pub info: String,
    pub custom: bool,
    pub linked: bool,
}

impl View {
    /// 未知版本、非数值、数组长度异常均交给通用编辑器，无条件保留原值。
    pub fn read(n: &V, meta: &V) -> Option<Self> {
        if n["type"] != CLASS
            || !prompt::fields(meta)
                .map(|(k, _)| k)
                .eq(prompt::fields(&META).map(|(k, _)| k))
        {
            return None;
        }
        let values = list(&n["widgets_values"]);
        if values.len() != 54 || !values[2].is_string() {
            return None;
        }
        let name = text(&values[0]);
        let i = OPTIONS.iter().position(|&s| s == name)?;
        let strength = values[1].as_f64()?;
        if !(0.0..=1.25).contains(&strength) {
            return None;
        }
        let custom = i == 3;
        let mut weights = preset(i);
        for (w, v) in weights.iter_mut().zip(&values[3..]) {
            if custom {
                *w = v.as_f64()?;
            }
            *w = (*w * strength).clamp(0., 1.);
        }
        let f = weights.map(fixed);
        let layers = f[6..48]
            .iter()
            .enumerate()
            .map(|(i, s)| format!("L{i:02}={s}"))
            .collect::<Vec<_>>()
            .join(" ");
        let info = format!(
            "{name} | strength {}\nvideo_embedder={}  text_proj={}  text_blocks={}/{}\ntime_embedding={}  shared_modulation={}\nlayers: {layers}\nfinal_norm={}  final_linear={}  video_head={}",
            fixed(strength),
            f[0],
            f[1],
            f[2],
            f[3],
            f[4],
            f[5],
            f[48],
            f[49],
            f[50]
        );
        let linked = list(&n["inputs"])
            .iter()
            .any(|p| p["widget"].is_object() && !p["link"].is_null());
        Some(Self {
            weights,
            info,
            custom,
            linked,
        })
    }

    /// 隐藏闲置自定义参数，保留仍有接线的参数，避免看不见正在使用的连接。
    pub fn hidden(&self, n: &V, k: &str) -> bool {
        !self.custom
            && k.starts_with("m_")
            && !(self.linked
                && list(&n["inputs"])
                    .iter()
                    .any(|p| p["name"] == k && !p["link"].is_null()))
    }
    pub fn height(&self, n: &V) -> f32 {
        let extra = if self.custom {
            51
        } else {
            list(&n["inputs"])
                .iter()
                .filter(|p| text(&p["name"]).starts_with("m_") && !p["link"].is_null())
                .count()
        };
        130. + CHART + 22. * extra as f32
    }

    pub fn chart(&self, p: &Painter, r: Rect, z: f32) {
        if !r.is_positive() || !p.clip_rect().intersects(r) {
            return;
        }
        p.rect_filled(r, 5., Color32::from_rgb(23, 26, 32));
        let area = r.shrink(7. * z);
        let step = area.width() / 42.;
        for (i, w) in self.weights[6..48].iter().enumerate() {
            let x = area.left() + step * i as f32;
            let h = area.height() * (*w as f32);
            let color = Color32::from_rgb(85 + (i * 2) as u8, 175, 237);
            p.rect_filled(
                Rect::from_min_size(pos2(x, area.bottom() - h), vec2(step * 0.80, h)),
                0.,
                color,
            );
        }
    }
}

/// 只有实际编辑和新建时写回摘要，读入旧图和缩放画布均不创建脏状态。
pub fn refresh(n: &mut V, meta: &V, resize: bool) {
    if let Some(view) = View::read(n, meta) {
        if resize {
            let [width, _] = pair(&n["size"]);
            let h = view.height(n);
            set_pair(&mut n["size"], [width.max(440.), h]);
        }
        n["widgets_values"][2] = json!(view.info);
    }
}

/// 强度和层权重有不同上界。只在用户操作时写入，原始数值的精度不受绘制影响。
pub fn editor(ui: &mut egui::Ui, view: &View, j: usize, v: &mut V) -> bool {
    if j == 0 {
        return false;
    }
    if j == 2 {
        if view.linked {
            ui.colored_label(Color32::LIGHT_YELLOW, "显示本地值，接线参数以执行时为准");
        }
        ui.label(&view.info);
        return true;
    }
    let Some(mut value) = v.as_f64() else {
        return false;
    };
    let max = if j == 1 { 1.25 } else { 1. };
    if ui
        .add(
            egui::Slider::new(&mut value, 0.0..=max)
                .step_by(0.01)
                .fixed_decimals(2),
        )
        .changed()
    {
        *v = json!(value);
    }
    true
}
