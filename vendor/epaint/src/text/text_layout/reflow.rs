//! Better-CUI 的多行文字缩放优化。保留整段的字形与位置信息，避免用截断
//! 前缀推测连字、组合字符或双向文字的形状。原有 Galley 命中时不进入这里。
//! 图集重建必须由 Fonts 连同 GalleyCache 一起清空，禁止跨视口共享 UV。

use super::{Arc, FontsImpl, Galley, LayoutJob, Paragraph, shape, wrap};

// 单视口只保留有限数量的长段。字节数约束同时限制普通字形和换行占用。
// 短标签的整形比查第二层缓存便宜，富文本多段也直接走上游路径。
const MAX_ENTRIES: usize = 32;
const MAX_BYTES: usize = 16 * 1024;

struct Entry {
    job: Arc<LayoutJob>,
    scale: f32,
    paragraphs: Vec<Paragraph>,
    used: bool,
}

#[derive(Default)]
pub(in crate::text) struct ShapeCache {
    entries: Vec<Entry>,
    bytes: usize,
}

impl ShapeCache {
    pub(in crate::text) fn eligible(job: &LayoutJob) -> bool {
        job.wrap.max_rows > 0
            && job.wrap.max_width.is_finite()
            && job.sections.len() == 1
            && (64..=4096).contains(&job.text.len())
    }

    /// 与上游 Galley 一致，整次绘制没有使用就淘汰。即使旧的完整排版命中，
    /// 也不延长这里的寿命，静止画布很快就能释放缩放用的额外内存。
    pub(in crate::text) fn flush(&mut self) {
        self.entries.retain_mut(|entry| {
            if std::mem::take(&mut entry.used) {
                true
            } else {
                self.bytes -= entry.job.text.len();
                false
            }
        });
    }

    /// 直接核对原文和完整格式，避免哈希冲突。使用当前 job 做折行、对齐、
    /// 溢出和网格构造，不能把上一帧的换行位置或裁剪状态带到下一帧。
    pub(in crate::text) fn layout(
        &mut self,
        fonts: &mut FontsImpl,
        scale: f32,
        job: Arc<LayoutJob>,
    ) -> Galley {
        job.debug_sanity_check();
        let paragraphs = if let Some(entry) = self.entries.iter_mut().find(|entry| {
            entry.scale == scale
                && entry.job.break_on_newline == job.break_on_newline
                && entry.job.text == job.text
                && entry.job.sections == job.sections
        }) {
            entry.used = true;
            entry.paragraphs.clone()
        } else {
            let paragraphs = shape(fonts, scale, &job);
            if self.entries.len() < MAX_ENTRIES && self.bytes + job.text.len() <= MAX_BYTES {
                self.bytes += job.text.len();
                self.entries.push(Entry {
                    job: Arc::clone(&job),
                    scale,
                    paragraphs: paragraphs.clone(),
                    used: true,
                });
            }
            paragraphs
        };
        wrap(fonts, scale, job, paragraphs)
    }
}
