//! ISO BMFF 和 Matroska 共用的绝对字节范围、读取上限和元数据选择规则。
//! 每种封装自行检查父子边界；仅读取被选中的一段 UTF-8 文本。
use super::{Embedded, NoGraph};
use anyhow::{Context, Result, ensure};
use std::io::{Read, Seek, SeekFrom};

pub(super) const MAX_TEXT: u64 = 64 << 20;

#[derive(Clone, Copy)]
pub(super) struct Span {
    pub(super) start: u64,
    pub(super) end: u64,
}
impl Span {
    pub(super) fn len(self) -> u64 {
        self.end - self.start
    }
    pub(super) fn skip(mut self, n: u64) -> Result<Self> {
        ensure!(self.len() >= n, "视频元数据头不完整");
        self.start += n;
        Ok(self)
    }
}
pub(super) struct Reader<R> {
    pub(super) stream: R,
    pub(super) left: usize,
}
impl<R: Read + Seek> Reader<R> {
    pub(super) fn bytes<const N: usize>(&mut self, s: Span) -> Result<[u8; N]> {
        ensure!(s.len() >= N as u64, "视频容器字段越界");
        self.stream.seek(SeekFrom::Start(s.start))?;
        let mut out = [0; N];
        self.stream.read_exact(&mut out)?;
        Ok(out)
    }
    pub(super) fn text(&mut self, span: Span) -> Result<String> {
        ensure!(span.len() <= MAX_TEXT, "视频工作流元数据超过 64 MiB");
        self.stream.seek(SeekFrom::Start(span.start))?;
        let mut data = vec![0; span.len() as usize];
        self.stream.read_exact(&mut data)?;
        while data.last() == Some(&0) {
            data.pop();
        }
        String::from_utf8(data).context("视频工作流不是 UTF-8 文本")
    }
}

#[derive(Default)]
pub(super) struct Tags {
    workflow: Option<Span>,
    prompt: Option<Span>,
}
impl Tags {
    /// 两种封装都只记录偏移。跨表、跨标签重复的同名字段无法确定版本，不静默取其一。
    pub(super) fn record(&mut self, workflow: bool, span: Span) -> Result<()> {
        let slot = if workflow {
            &mut self.workflow
        } else {
            &mut self.prompt
        };
        ensure!(slot.is_none(), "视频包含重复的工作流或执行图字段");
        *slot = Some(span);
        Ok(())
    }
    /// 完整画布保留布局和未执行分支。即使损坏也不静默改用 prompt。
    pub(super) fn finish(self, source: &mut Reader<impl Read + Seek>) -> Result<Embedded<String>> {
        if let Some(doc) = self.workflow {
            return Ok(Embedded::Workflow(source.text(doc)?));
        }
        if let Some(api) = self.prompt {
            return Ok(Embedded::Prompt(source.text(api)?));
        }
        Err(NoGraph.into())
    }
}
