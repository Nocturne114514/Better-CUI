//! 使用内存中的最小 EBML 结构隔离边界错误。真实封装和拖放见 original_tests。
use super::*;
use std::io::Cursor;

fn element(id: u32, bytes: &[u8]) -> Vec<u8> {
    // 短字段故意使用两字节长度。真实画布可超过 16 KiB，再用四字节长度。
    assert!(bytes.len() < 0x0fff_ffff);
    let raw = id.to_be_bytes();
    let id = &raw[(id.leading_zeros() / 8) as usize..];
    if bytes.len() < 0x3fff {
        [id, &(0x4000 | bytes.len() as u16).to_be_bytes(), bytes].concat()
    } else {
        [id, &(0x1000_0000 | bytes.len() as u32).to_be_bytes(), bytes].concat()
    }
}
fn simple(name: &[u8], text: &[u8]) -> Vec<u8> {
    // 故意先写值，名称必须来自同一个 SimpleTag。
    element(
        SIMPLE,
        &[element(STRING, text), element(NAME, name)].concat(),
    )
}
fn header(doc: &[u8]) -> Vec<u8> {
    element(HEADER, &element(0x4282, doc))
}
fn movie(data: &[u8]) -> Vec<u8> {
    [header(b"webm"), element(SEGMENT, data)].concat()
}
fn tags(data: &[u8]) -> Vec<u8> {
    element(TAGS, &element(TAG, data))
}
fn decode(bytes: &[u8]) -> Result<serde_json::Value> {
    read(Cursor::new(bytes), bytes.len() as u64)?.parse()
}

#[test]
fn embedded_ebml_tag_boundaries_and_priority() -> Result<()> {
    let api = br#"{"7":{"class_type":"Test","inputs":{}}}"#;
    let graph = r#"{"title":"短片","nodes":[]}"#.as_bytes();
    let prompt = simple(b"PROMPT", api);
    let complete = simple(b"WoRkFlOw\0", graph);
    let mut fake = tags(&complete);
    fake.extend_from_slice(b"\xff");
    let targeted = tags(&[complete.clone(), element(TARGETS, &element(0x63c5, &[1]))].concat());
    let ignored = [
        element(CLUSTER, &fake),
        element(0x1941a469, &fake),
        targeted,
        tags(&simple(b"workflow\0alias", graph)),
        tags(&element(
            SIMPLE,
            &[element(NAME, b"title"), complete.clone()].concat(),
        )),
    ]
    .concat();
    assert!(decode(&movie(&ignored)).unwrap_err().is::<NoGraph>());
    assert_eq!(decode(&movie(&tags(&prompt)))?["7"]["class_type"], "Test");
    let mut body = ignored;
    body.extend(tags(&simple(b"prompt", b"\xff")));
    body.extend(tags(&complete));
    assert_eq!(decode(&movie(&body))?["title"], "短片");
    body.extend(tags(&complete));
    assert!(decode(&movie(&body)).is_err());
    let bad = movie(&[tags(&prompt), tags(&simple(b"workflow", b"{"))].concat());
    assert!(decode(&bad).unwrap_err().to_string().contains("workflow"));
    let alt = [header(b"unrelated"), element(SEGMENT, &tags(&complete))].concat();
    assert!(decode(&alt).unwrap_err().is::<NoGraph>());
    Ok(())
}

#[test]
fn embedded_ebml_streaming_and_invalid_sizes() -> Result<()> {
    let tags = tags(&simple(b"workflow", br#"{"nodes":[]}"#));
    let file = movie(&tags);
    for len in 0..file.len() {
        assert!(decode(&file[..len]).is_err());
    }
    for malformed in [
        &b"\x00"[..],
        b"\x01\x00\x00\x00\x01\x80",
        b"\xec\x00",
        b"\x67\xc8\xff",
        b"\x73\x73\xfe",
    ] {
        let bad = movie(&element(TAGS, malformed));
        assert!(!decode(&bad).unwrap_err().is::<NoGraph>());
    }
    // 未知长度的流在 Cluster 中包含伪标签，之后才出现全局标签。
    let mut stream = header(b"matroska");
    stream.extend(SEGMENT.to_be_bytes());
    stream.extend([1, 255, 255, 255, 255, 255, 255, 255]);
    stream.extend(CLUSTER.to_be_bytes());
    stream.push(0xff);
    stream.extend(element(0xa3, &tags));
    assert!(decode(&stream).unwrap_err().is::<NoGraph>());
    stream.extend(tags);
    assert!(decode(&stream)?["nodes"].is_array());
    let mut reader = Reader {
        stream: Cursor::new(&file),
        left: 0,
    };
    assert!(
        reader
            .element(
                &mut Span {
                    start: 0,
                    end: file.len() as u64
                },
                Level::File
            )
            .is_err()
    );
    Ok(())
}

/// 一个 5 GiB 的 Cluster，只暴露开头和尾部两个窗口。任何正文读取均失败，
/// 既能验证大文件的偏移，也能防止以后改为把视频整体读进内存。
#[test]
fn embedded_ebml_skips_large_cluster() -> Result<()> {
    const GAP: u64 = 5 << 30;
    struct Sparse {
        pos: u64,
        head: Vec<u8>,
        tail: Vec<u8>,
    }
    impl Read for Sparse {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let base = self.head.len() as u64;
            let src = if self.pos < base {
                &self.head[self.pos as usize..]
            } else if self.pos >= base + GAP {
                &self.tail[(self.pos - base - GAP) as usize..]
            } else {
                panic!("不应读取压缩视频")
            };
            buf.copy_from_slice(&src[..buf.len()]);
            self.pos += buf.len() as u64;
            Ok(buf.len())
        }
    }
    impl Seek for Sparse {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            let SeekFrom::Start(pos) = to else { panic!() };
            self.pos = pos;
            Ok(pos)
        }
    }
    let mut head = header(b"webm");
    head.extend(SEGMENT.to_be_bytes());
    head.push(0xff);
    head.extend(CLUSTER.to_be_bytes());
    head.extend(((1 << 56) | GAP).to_be_bytes());
    let tail = tags(&simple(b"workflow", br#"{"nodes":[]}"#));
    let size = (head.len() + tail.len()) as u64 + GAP;
    assert!(read(Sparse { pos: 0, head, tail }, size)?.parse()?["nodes"].is_array());
    Ok(())
}

/// 本地真实工作流只在内存中封入全局标签，逐份核对全部节点和扩展字段。
/// 不连接服务、不落盘视频或截图、不将文件名和提示词写入验证记录。
#[test]
#[ignore = "设置 BETTER_CUI_TEXT_WORKFLOWS 指向只读画布样本目录"]
fn embedded_ebml_local_corpus() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let mut cpu = crate::native::Cpu::new();
    let (mut files, mut large) = (0, 0);
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let expected = crate::graph::load(&path)?;
        let json = serde_json::to_vec(&expected)?;
        let raw = movie(&tags(&simple(b"WORKFLOW", &json)));
        let restored = crate::graph::validate(decode(&raw)?)?;
        ensure!(restored == expected, "第 {files} 个画布元数据变化");
        let mut app = crate::app::App::new(restored, None, String::new());
        cpu.snapshot(&mut app, None)?;
        ensure!(app.doc == expected, "第 {files} 个画布绘制后变化");
        files += 1;
        large += usize::from(json.len() >= 0x3fff);
    }
    ensure!(files > 0, "缺少本地工作流");
    println!(
        "embedded_ebml_local files={files} rendered={files} over_16k={large} fields=match writes=0 submitted=0"
    );
    Ok(())
}
