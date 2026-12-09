//! ID3v2 坏帧自愈（D34）：现实中存在 2 字节的 `POPM`，lofty 会因此整文件解析失败。

use std::path::{Path, PathBuf};

use mtw_core::model::{CoverSpec, FieldValue, TagPatch, WriteRequest};
use mtw_core::tags::CoverAction;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// 合成一个「ID3v2.3 + 一堆正常帧 + 一个 2 字节 POPM + 原始音频帧」的 mp3。
fn bad_mp3(dir: &Path) -> PathBuf {
    let src = std::fs::read(fixtures().join("t.mp3")).unwrap();
    let size = (u32::from(src[6] & 0x7f) << 21)
        | (u32::from(src[7] & 0x7f) << 14)
        | (u32::from(src[8] & 0x7f) << 7)
        | u32::from(src[9] & 0x7f);
    let audio = &src[10 + size as usize..];

    let mut frames = Vec::new();
    // TIT2：编码 0x01 = UTF-16（带 BOM），与真实文件一致
    let text: Vec<u8> = vec![0x01, 0xff, 0xfe]
        .into_iter()
        .chain("坏帧测试".encode_utf16().flat_map(|c| c.to_le_bytes()))
        .collect();
    frames.extend_from_slice(b"TIT2");
    frames.extend_from_slice(&(text.len() as u32).to_be_bytes());
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&text);
    // 2 字节 POPM：lofty 要求 >= 6（email\0 + rating + counter）
    frames.extend_from_slice(b"POPM");
    frames.extend_from_slice(&2u32.to_be_bytes());
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&[0x41, 0x41]);

    let tag_size = frames.len() as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"ID3\x03\x00\x00");
    out.extend_from_slice(&[
        ((tag_size >> 21) & 0x7f) as u8,
        ((tag_size >> 14) & 0x7f) as u8,
        ((tag_size >> 7) & 0x7f) as u8,
        (tag_size & 0x7f) as u8,
    ]);
    out.extend_from_slice(&frames);
    out.extend_from_slice(audio);

    let p = dir.join("bad.mp3");
    std::fs::write(&p, &out).unwrap();
    p
}

#[test]
fn repairs_undersized_popm_and_keeps_audio() {
    let dir = tempfile::tempdir().unwrap();
    let p = bad_mp3(dir.path());
    let before = std::fs::read(&p).unwrap();

    // 修之前：lofty 直接拒绝
    assert!(
        mtw_core::tags::read(&p).is_ok(),
        "read 应该自愈而不是报错（内部先修再读）"
    );

    let after = std::fs::read(&p).unwrap();
    assert_eq!(before.len(), after.len(), "标签块总长度必须不变");
    let tag_len = 10 + (((before[6] & 0x7f) as usize) << 21)
        + (((before[7] & 0x7f) as usize) << 14)
        + (((before[8] & 0x7f) as usize) << 7)
        + (before[9] & 0x7f) as usize;
    assert_eq!(before[tag_len..], after[tag_len..], "音频字节一个都不能动");
    assert!(!after[..tag_len].windows(4).any(|w| w == b"POPM"), "坏帧应被摘掉");
    assert!(after[..tag_len].windows(4).any(|w| w == b"TIT2"), "好帧要保留");

    // 修完之后：读得到标题、且不再报修复（幂等）
    let tags = mtw_core::tags::read(&p).unwrap();
    assert_eq!(tags.tags.title.as_deref(), Some("坏帧测试"));
    assert!(tags.warnings.is_empty(), "{:?}", tags.warnings);

    // 第一次读要给出修复提示
    let dir2 = tempfile::tempdir().unwrap();
    let p2 = bad_mp3(dir2.path());
    let first = mtw_core::tags::read(&p2).unwrap();
    assert!(
        first.warnings.iter().any(|w| w.contains("POPM")),
        "{:?}",
        first.warnings
    );
}

#[test]
fn repaired_file_is_writable() {
    let dir = tempfile::tempdir().unwrap();
    let p = bad_mp3(dir.path());

    let req = WriteRequest {
        patch: TagPatch {
            title: FieldValue::Set("修好之后写的标题".into()),
            ..Default::default()
        },
        cover: CoverSpec::Keep,
        rename: false,
        dry_run: false,
        strip_id3: true,
    };
    let report = mtw_core::tags::write(&p, &req, &CoverAction::Keep).unwrap();
    assert!(!report.dry_run);
    let tags = mtw_core::tags::read(&p).unwrap();
    assert_eq!(tags.tags.title.as_deref(), Some("修好之后写的标题"));
}

#[test]
fn tag_only_file_reports_missing_audio() {
    // 7 KB 的「空壳」：整个文件就是一个 ID3v2.3 标签，一个音频帧都没有
    let dir = tempfile::tempdir().unwrap();
    let src = std::fs::read(fixtures().join("t.mp3")).unwrap();
    let size = (u32::from(src[6] & 0x7f) << 21)
        | (u32::from(src[7] & 0x7f) << 14)
        | (u32::from(src[8] & 0x7f) << 7)
        | u32::from(src[9] & 0x7f);
    let mut tag = src[..10 + size as usize].to_vec();
    // 把标签头声明的大小改成「正好等于剩余文件长度」= 没有音频
    let body = tag.len() - 10;
    tag[6] = ((body >> 21) & 0x7f) as u8;
    tag[7] = ((body >> 14) & 0x7f) as u8;
    tag[8] = ((body >> 7) & 0x7f) as u8;
    tag[9] = (body & 0x7f) as u8;
    let p = dir.path().join("empty.mp3");
    std::fs::write(&p, &tag).unwrap();

    let err = mtw_core::tags::read(&p).map(|_| ()).unwrap_err().to_string();
    assert!(err.contains("没有音频数据"), "{err}");
    assert!(!err.contains("failed to parse"), "别把 lofty 那句话说给用户：{err}");
}
