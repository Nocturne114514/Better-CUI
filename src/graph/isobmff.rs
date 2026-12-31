//! 从 ISO BMFF 容器恢复 ComfyUI / VideoHelperSuite 的工作流。
//! 只跟随盒子边界与 mdta 键表，不在码流中猜测 JSON，也不启动 FFmpeg。
//! 大文件只读路径上的头部和两项文本，视频数据 mdat 即使在 moov 之前也可直接跳过。
use super::{
    Embedded,
    video::{Reader, Span, Tags},
};
use anyhow::{Context, Result, ensure};
use std::io::{Read, Seek};

const MAX_BOXES: usize = 131_072;

impl<R: Read + Seek> Reader<R> {
    /// 只推进当前父盒子。size=0 表示占用余下空间，size=1 后面跟 64 位长度。
    /// 子盒子的声明必须落在父范围内，防止损坏长度回绕或无限循环。
    fn next(&mut self, parent: &mut Span) -> Result<Option<([u8; 4], Span)>> {
        if parent.len() == 0 {
            return Ok(None);
        }
        self.left = self.left.checked_sub(1).context("视频容器分块过多")?;
        let [a, b, c, d, e, f, g, h] = self.bytes(*parent)?;
        let mut payload = parent.skip(8)?;
        let size = match u32::from_be_bytes([a, b, c, d]) {
            0 => parent.len(),
            1 => {
                let size = u64::from_be_bytes(self.bytes(payload)?);
                payload = payload.skip(8)?;
                size
            }
            size => u64::from(size),
        };
        ensure!(
            size <= parent.len() && size >= payload.start - parent.start,
            "视频容器分块长度无效"
        );
        parent.start += size;
        payload.end = parent.start;
        Ok(Some(([e, f, g, h], payload)))
    }
    fn metadata(&mut self, mut parent: Span, tags: &mut Tags) -> Result<()> {
        // meta 是 FullBox，子项在 version/flags 之后。先定位两份表，
        // 允许将 ilst 写在 keys 之前。每个 meta 的序号独立，从 1 开始。
        parent = parent.skip(4)?;
        let (mut keys, mut items) = (None, None);
        while let Some((kind, span)) = self.next(&mut parent)? {
            match &kind {
                b"keys" => keys = Some(span),
                b"ilst" => items = Some(span),
                _ => {}
            }
        }
        let (Some(keys), Some(mut items)) = (keys, items) else {
            return Ok(());
        };
        let count = u32::from_be_bytes(self.bytes(keys.skip(4)?)?);
        let mut index = keys.skip(8)?;
        ensure!(u64::from(count) <= index.len() / 8, "视频元数据键数量无效");
        let mut selected = std::collections::HashMap::new();
        for i in 1..=count {
            // 键条目的头部是 32 位长度和命名空间，不能把 0 或 1 当作盒子特例。
            self.left = self.left.checked_sub(1).context("视频元数据键过多")?;
            let [a, b, c, d, e, f, g, h] = self.bytes(index)?;
            let size = u64::from(u32::from_be_bytes([a, b, c, d]));
            ensure!((8..=index.len()).contains(&size), "视频元数据键长度无效");
            if &[e, f, g, h] == b"mdta" {
                let name = index.skip(8)?;
                if size == 16 && self.bytes::<8>(name)?.eq_ignore_ascii_case(b"workflow") {
                    selected.insert(i, true);
                } else if size == 14 && self.bytes::<6>(name)?.eq_ignore_ascii_case(b"prompt") {
                    selected.insert(i, false);
                }
            }
            index.start += size;
        }
        if selected.is_empty() {
            return Ok(());
        }
        while let Some((k, mut item)) = self.next(&mut items)? {
            let Some(&workflow) = selected.get(&u32::from_be_bytes(k)) else {
                continue;
            };
            let mut found = false;
            while let Some((kind, data)) = self.next(&mut item)? {
                if &kind != b"data" {
                    continue;
                }
                found = true;
                // data 的前八字节是编码标记和地区，不属于 UTF-8 正文。
                let content = data.skip(8)?;
                tags.record(workflow, content)?;
            }
            ensure!(found, "视频工作流缺少 data 字段");
        }
        Ok(())
    }
    fn walk(&mut self, mut span: Span, level: Level, tags: &mut Tags) -> Result<()> {
        while let Some((kind, child)) = self.next(&mut span)? {
            match (&kind, level) {
                (b"moov", Level::File) => self.walk(child, Level::Movie, tags)?,
                (b"udta", Level::File | Level::Movie) => self.walk(child, Level::User, tags)?,
                (b"meta", Level::Movie | Level::User | Level::File) => {
                    self.metadata(child, tags)?
                }
                _ => {}
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy)]
enum Level {
    File,
    Movie,
    User,
}

/// 与图片路径保持相同优先级。两种元数据并存时只读取画布，
/// 即使画布正文损坏也不自动改用丢失布局和未执行分支的 prompt。
pub(super) fn read(stream: impl Read + Seek, size: u64) -> Result<Embedded<String>> {
    let mut source = Reader {
        stream,
        left: MAX_BOXES,
    };
    let mut tags = Tags::default();
    source.walk(
        Span {
            start: 0,
            end: size,
        },
        Level::File,
        &mut tags,
    )?;
    tags.finish(&mut source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{NoGraph, video::MAX_TEXT};
    use std::io::{Cursor, SeekFrom};

    fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [
            ((body.len() + 8) as u32).to_be_bytes().as_slice(),
            name,
            body,
        ]
        .concat()
    }

    // 反序写入 ilst，且置于键表之前。未知项含无效 UTF-8，不应被读取。
    fn movie(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut keys = vec![0; 4];
        keys.extend((entries.len() as u32).to_be_bytes());
        let mut items = vec![];
        for (i, (name, value)) in entries.iter().enumerate() {
            keys.extend(atom(b"mdta", name.as_bytes()));
            let data = atom(b"data", &[&[0; 8][..], value].concat());
            items.push(atom(&((i + 1) as u32).to_be_bytes(), &data));
        }
        items.reverse();
        let meta = [
            vec![0; 4],
            atom(b"ilst", &items.concat()),
            atom(b"keys", &keys),
        ]
        .concat();
        atom(b"moov", &atom(b"udta", &atom(b"meta", &meta)))
    }

    fn decode(bytes: &[u8]) -> Result<serde_json::Value> {
        read(Cursor::new(bytes), bytes.len() as u64)?.parse()
    }

    #[test]
    fn embedded_video_keys_and_priority() -> Result<()> {
        let api = br#"{"1":{"class_type":"Test","inputs":{}}}"#;
        let doc = "{\"nodes\":[],\"title\":\"工作流\"}\0";
        let mut v = movie(&[
            ("prompt", api),
            ("encoder", b"\xff"),
            ("WORKFLOW", doc.as_bytes()),
        ]);
        v[..4].fill(0);
        assert_eq!(decode(&v)?["title"], "工作流");
        assert_eq!(
            decode(&movie(&[("prompt", api)]))?["1"]["class_type"],
            "Test"
        );
        assert!(decode(&movie(&[("prompt", api), ("workflow", b"{")])).is_err());
        assert!(decode(&movie(&[("workflow", b"{}"), ("workflow", doc.as_bytes())])).is_err());
        assert!(
            decode(&movie(&[("artist", api)]))
                .unwrap_err()
                .is::<NoGraph>()
        );
        assert!(decode(&atom(b"mdat", &v)).unwrap_err().is::<NoGraph>());
        let mut file = tempfile::NamedTempFile::new()?;
        std::io::Write::write_all(&mut file, br#"  {"ftyp":true}"#)?;
        assert_eq!(crate::graph::read_data(file.path())?["ftyp"], true);
        Ok(())
    }

    #[test]
    fn embedded_video_rejects_invalid_bounds() {
        let mut v = movie(&[("prompt", b"{}")]);
        for i in 1..v.len() {
            assert!(read(Cursor::new(&v), i as u64).is_err());
        }
        for tag in [b"meta", b"mdta", b"data", b"ilst"] {
            let pos = v.windows(4).position(|s| s == tag).unwrap();
            let saved = v[pos - 4..pos].to_vec();
            for size in [1u32, 7, u32::MAX] {
                v[pos - 4..pos].copy_from_slice(&size.to_be_bytes());
                assert!(read(Cursor::new(&v), v.len() as u64).is_err());
            }
            v[pos - 4..pos].copy_from_slice(&saved);
        }
        let mut r = Reader {
            stream: Cursor::new([]),
            left: MAX_BOXES,
        };
        assert!(
            r.text(Span {
                start: 0,
                end: MAX_TEXT + 1
            })
            .is_err()
        );
    }

    /// 在内存中模拟超过 4 GiB 的视频。任何试图遍历视频正文的读取都会失败。
    #[test]
    fn embedded_video_skips_extended_mdat() -> Result<()> {
        const OFFSET: u64 = (1u64 << 32) + 33;
        struct Sparse {
            pos: u64,
            end: Vec<u8>,
        }
        impl Seek for Sparse {
            fn seek(&mut self, dst: SeekFrom) -> std::io::Result<u64> {
                let SeekFrom::Start(pos) = dst else { panic!() };
                self.pos = pos;
                Ok(pos)
            }
        }
        impl Read for Sparse {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let header = [b"\0\0\0\x01mdat".as_slice(), &OFFSET.to_be_bytes()].concat();
                let src = match self.pos {
                    0..=15 => &header[self.pos as usize..],
                    OFFSET.. => &self.end[(self.pos - OFFSET) as usize..],
                    _ => panic!("不应读取媒体内容"),
                };
                buf.copy_from_slice(&src[..buf.len()]);
                self.pos += buf.len() as u64;
                Ok(buf.len())
            }
        }
        let end = movie(&[("workflow", br#"{"nodes":[]}"#)]);
        let size = OFFSET + end.len() as u64;
        assert!(read(Sparse { pos: 0, end }, size)?.parse()?["nodes"].is_array());
        Ok(())
    }
}
