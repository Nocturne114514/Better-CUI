//! 读取 ComfyUI SaveWEBM / SaveVideo 写入的 Matroska 全局文本标签。
//! 只沿 Segment → Tags → Tag → SimpleTag 访问，不在压缩数据和附件中搜索字节串。
//! 元素 ID、长度和作用域见 RFC 8794 与 Matroska Elements 的 Tagging 表。
use super::{
    Embedded, NoGraph,
    video::{Reader, Span, Tags},
};
use anyhow::{Context, Result, ensure};
use std::io::{Read, Seek, SeekFrom};

const HEADER: u32 = 0x1a45dfa3;
const SEGMENT: u32 = 0x18538067;
const CLUSTER: u32 = 0x1f43b675;
const TAGS: u32 = 0x1254c367;
const TAG: u32 = 0x7373;
const TARGETS: u32 = 0x63c0;
const SIMPLE: u32 = 0x67c8;
const NAME: u32 = 0x45a3;
const STRING: u32 = 0x4487;

// 常规文件按整个 Cluster 跳过，即使流式文件必须遍历单帧头，也限制总工作量。
const MAX_ELEMENTS: usize = 262_144;

/// 输入已定位在字段首字节。ID 保留宽度标记，长度去掉标记；全 1 的长度另作处理。
/// 不读满固定八字节，避免越过短元素边界或将帧正文读入解析器。
fn vint(mut input: impl Read, parent: &mut Span, id: bool) -> Result<(u64, bool)> {
    *parent = parent.skip(1)?;
    let mut bytes = [0u8; 8];
    input.read_exact(&mut bytes[..1])?;
    let n = bytes[0].leading_zeros() as usize + 1;
    ensure!(n <= if id { 4 } else { 8 }, "EBML 变长字段无效");
    *parent = parent.skip((n - 1) as u64)?;
    input.read_exact(&mut bytes[1..n])?;
    let raw = u64::from_be_bytes(bytes) >> ((8 - n) * 8);
    let marker = 1u64 << (7 * n);
    let data = raw - marker;
    let unknown = data == marker - 1;
    if id {
        ensure!(!unknown, "EBML 元素 ID 无效");
        Ok((raw, false))
    } else {
        Ok((data, unknown))
    }
}

#[derive(Clone, Copy)]
enum Level {
    File,
    Segment,
    Metadata,
}

impl<R: Read + Seek> Reader<R> {
    fn element(&mut self, parent: &mut Span, level: Level) -> Result<Option<(u32, Span)>> {
        if parent.len() == 0 {
            return Ok(None);
        }
        self.left = self.left.checked_sub(1).context("EBML 元素过多")?;
        self.stream.seek(SeekFrom::Start(parent.start))?;
        let (id, _) = vint(&mut self.stream, parent, true)?;
        let id = id as u32;
        let (size, unknown) = vint(&mut self.stream, parent, false)?;
        let len = if unknown {
            match (id, level) {
                (SEGMENT, Level::File) => parent.len(),
                // 未知长度的 Cluster 由下一个同级元素结束。逐个跳过其子元素，
                // 包括完整的 BlockGroup 和 SimpleBlock，遇到 Tags 就已回到 Segment 层。
                (CLUSTER, Level::Segment) => 0,
                _ => anyhow::bail!("EBML 元素无法确定边界"),
            }
        } else {
            size
        };
        let start = parent.start;
        *parent = parent.skip(len)?;
        Ok(Some((
            id,
            Span {
                start,
                end: parent.start,
            },
        )))
    }

    fn metadata_element(&mut self, parent: &mut Span) -> Result<Option<(u32, Span)>> {
        self.element(parent, Level::Metadata)
    }

    /// 同一 Tag 可含多个 SimpleTag。只接受直接子项，不把子标题或局部属性当作文档。
    fn simple_tag(&mut self, mut tag: Span, tags: &mut Tags) -> Result<()> {
        let (mut name, mut value) = (None, None);
        while let Some((kind, span)) = self.metadata_element(&mut tag)? {
            match kind {
                NAME => ensure!(name.replace(span).is_none(), "EBML 标签名称重复"),
                STRING => ensure!(value.replace(span).is_none(), "EBML 标签文本重复"),
                _ => {}
            }
        }
        // 非目标标签的正文可能是任意大小或编码。先匹配名称，再保留偏移。
        let Some(name) = name.filter(|s| s.len() <= 32) else {
            return Ok(());
        };
        let mut bytes = [0u8; 32];
        let key = &mut bytes[..name.len() as usize];
        self.stream.seek(SeekFrom::Start(name.start))?;
        self.stream.read_exact(key)?;
        // 只剥离尾部填充，不能把含内嵌 NUL 的其他标签截断成工作流。
        let key = &key[..key.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1)];
        let workflow = key.eq_ignore_ascii_case(b"workflow");
        if workflow || key.eq_ignore_ascii_case(b"prompt") {
            tags.record(workflow, value.context("视频工作流缺少文本值")?)?;
        }
        Ok(())
    }

    fn tag(&mut self, mut tag: Span, tags: &mut Tags) -> Result<()> {
        // Targets 可出现在 SimpleTag 之后。先确认不是某个音轨、章节或附件
        // 的私有标签，再解析名字。空 Targets 和省略 Targets 均表示全局。
        let mut children = tag;
        while let Some((kind, mut span)) = self.metadata_element(&mut children)? {
            if kind == TARGETS {
                while let Some((id, _)) = self.metadata_element(&mut span)? {
                    if matches!(id, 0x63c4..=0x63c7 | 0x63c9) {
                        return Ok(());
                    }
                }
            }
        }
        while let Some((kind, span)) = self.metadata_element(&mut tag)? {
            if kind == SIMPLE {
                self.simple_tag(span, tags)?;
            }
        }
        Ok(())
    }
}

pub(super) fn read(stream: impl Read + Seek, size: u64) -> Result<Embedded<String>> {
    let mut reader = Reader {
        stream,
        left: MAX_ELEMENTS,
    };
    let mut file = Span {
        start: 0,
        end: size,
    };
    let Some((HEADER, mut header)) = reader.element(&mut file, Level::File)? else {
        return Err(NoGraph.into());
    };
    let mut supported = false;
    while let Some((kind, span)) = reader.metadata_element(&mut header)? {
        if kind == 0x4282 {
            supported = match span.len() {
                4 => reader.bytes::<4>(span)? == *b"webm",
                8 => reader.bytes::<8>(span)? == *b"matroska",
                _ => false,
            };
        }
    }
    if !supported {
        return Err(NoGraph.into());
    }
    let mut tags = Tags::default();
    while let Some((id, mut segment)) = reader.element(&mut file, Level::File)? {
        if id != SEGMENT {
            continue;
        }
        while let Some((kind, mut body)) = reader.element(&mut segment, Level::Segment)? {
            if kind == TAGS {
                while let Some((tag, span)) = reader.metadata_element(&mut body)? {
                    if tag == TAG {
                        reader.tag(span, &mut tags)?;
                    }
                }
            }
        }
    }
    tags.finish(&mut reader)
}

#[cfg(test)]
mod tests;
