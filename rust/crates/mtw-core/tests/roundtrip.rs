//! 标签读写回环测试：覆盖 docs/api.md §7.5 实测结论。

use std::path::{Path, PathBuf};

use lofty::config::WriteOptions;
use lofty::tag::{Accessor, TagExt};
use mtw_core::model::{
    CoverSpec, FieldValue, Multi, Numberish, Sidecar, TagPatch, WriteRequest,
};
use mtw_core::tags::{self, CoverAction};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// 每个用例在临时目录里拷贝一份 fixture，避免互相污染。
fn copy(name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let src = fixtures().join(name);
    let dst = dir.path().join(name);
    std::fs::copy(&src, &dst).unwrap();
    (dir, dst)
}

fn cover_bytes() -> Vec<u8> {
    std::fs::read(fixtures().join("cover.jpg")).unwrap()
}

fn patch() -> TagPatch {
    TagPatch {
        title: FieldValue::Set("稻香".into()),
        artist: FieldValue::Set(Multi(vec!["周杰伦".into(), "杨瑞".into()])),
        albumartist: FieldValue::Set(Multi(vec!["周杰伦".into()])),
        album: FieldValue::Set("魔杰座".into()),
        genre: FieldValue::Set(Multi(vec!["Pop".into(), "Rock".into()])),
        year: FieldValue::Set(Numberish {
            number: Some(2008),
            total: None,
        }),
        track_number: FieldValue::Set(Numberish {
            number: Some(1),
            total: Some(10),
        }),
        disc_number: FieldValue::Set(Numberish {
            number: Some(1),
            total: None,
        }),
        comment: FieldValue::Set("测试描述".into()),
        lyrics: FieldValue::Set("[00:00.00]测试歌词".into()),
        release_type: FieldValue::Set("album".into()),
        language: FieldValue::Set("中文".into()),
        ..Default::default()
    }
}

fn write_and_read(file: &Path) -> mtw_core::model::Tags {
    let req = WriteRequest {
        patch: patch(),
        cover: CoverSpec::Keep,
        sidecar: Sidecar::default(),
        rename: false,
        dry_run: false,
        strip_id3: true,
    };
    let action = CoverAction::Set {
        bytes: cover_bytes(),
        mime: Some("jpeg".into()),
    };
    tags::write(file, &req, &action).expect("write 失败");
    tags::read(file).expect("read 失败")
}

/// 12 种容器中能造出素材的 8 种，全部要求：写进去 → 读回来一致。
#[test]
fn roundtrip_all_containers() {
    let cases: &[(&str, bool)] = &[
        // (文件名, 是否支持多值 artist)
        ("t.flac", true),
        ("t.ogg", true),
        ("t.opus", true),
        ("t.mp3", true),
        ("t.wav", true),
        ("t.aiff", true),
        ("t.m4a", true),
        ("t.wv", false), // APEv2：写入时按 "/" 连接
    ];

    for (name, multi_artist) in cases {
        let (_dir, file) = copy(name);
        let tags = write_and_read(&file);
        let set = &tags.tags;

        assert_eq!(set.title.as_deref(), Some("稻香"), "{name} title");
        assert_eq!(set.album.as_deref(), Some("魔杰座"), "{name} album");
        assert_eq!(
            set.albumartist,
            vec!["周杰伦".to_string()],
            "{name} albumartist"
        );
        assert_eq!(set.year, Some(2008), "{name} year");
        assert_eq!(set.track_number, Some(1), "{name} track");
        assert_eq!(set.track_total, Some(10), "{name} track_total");
        assert_eq!(set.disc_number, Some(1), "{name} disc");
        assert!(set.comment.is_some(), "{name} comment");
        assert!(
            set.lyrics.as_deref().unwrap_or_default().contains("测试歌词"),
            "{name} lyrics = {:?}",
            set.lyrics
        );
        assert_eq!(set.release_type.as_deref(), Some("album"), "{name} release_type");
        assert_eq!(set.language.as_deref(), Some("中文"), "{name} language");

        if *multi_artist {
            assert_eq!(
                set.artist,
                vec!["周杰伦".to_string(), "杨瑞".to_string()],
                "{name} artist 多值"
            );
        } else {
            // APEv2 写的是单个 "周杰伦/杨瑞"
            assert_eq!(set.artist.len(), 1, "{name} artist 单值: {:?}", set.artist);
            assert!(set.artist[0].contains("周杰伦"), "{name} artist 内容");
        }

        // 封面：8 种容器都能写能读（Mp4 的 pic_type 会退化成 Other，但字节在）
        let cover = tags.cover.as_ref().unwrap_or_else(|| panic!("{name} 无封面"));
        assert_eq!(cover.bytes, cover_bytes().len(), "{name} 封面字节数");
        assert!(cover.width > 0 && cover.height > 0, "{name} 封面尺寸");
    }
}

/// 三态语义：null 清空、缺省保留。
#[test]
fn tri_state_patch() {
    let (_dir, file) = copy("t.flac");
    let mut req = WriteRequest {
        patch: patch(),
        ..Default::default()
    };
    tags::write(&file, &req, &CoverAction::Keep).unwrap();

    // 只清空 comment，其他不动
    req.patch = TagPatch {
        comment: FieldValue::Clear,
        ..Default::default()
    };
    tags::write(&file, &req, &CoverAction::Keep).unwrap();
    let set = tags::read(&file).unwrap().tags;
    assert!(set.comment.is_none(), "comment 应被清空");
    assert_eq!(set.title.as_deref(), Some("稻香"), "title 不应受影响");
    assert_eq!(set.artist.len(), 2, "artist 不应受影响");
}

/// `""` 必须等价于清空（docs/api.md §2.3），而不是写入空字符串。
#[test]
fn empty_string_clears_text_field() {
    let (_dir, file) = copy("t.flac");
    let mut req = WriteRequest {
        patch: patch(),
        ..Default::default()
    };
    tags::write(&file, &req, &CoverAction::Keep).unwrap();

    req.patch = TagPatch {
        title: FieldValue::Set(String::new()),
        album: FieldValue::Set("   ".into()),
        ..Default::default()
    };
    tags::write(&file, &req, &CoverAction::Keep).unwrap();

    let set = tags::read(&file).unwrap().tags;
    assert!(set.title.is_none(), "空串应删除 title，实际 {:?}", set.title);
    assert!(set.album.is_none(), "纯空白也应删除 album");
    assert_eq!(set.artist.len(), 2, "未提及的字段不应受影响");
}

/// 重命名：目标已存在时要报冲突而不是覆盖。
#[test]
fn rename_conflict_does_not_overwrite() {
    let (dir, file) = copy("t.flac");
    let mut req = WriteRequest {
        patch: patch(),
        rename: true,
        ..Default::default()
    };
    req.patch.filename = FieldValue::Set("${title}".into());

    // 预先占用目标名
    let target = dir.path().join("稻香.flac");
    std::fs::write(&target, b"occupied").unwrap();

    let err = tags::write(&file, &req, &CoverAction::Keep).unwrap_err();
    assert!(
        matches!(err, mtw_core::CoreError::RenameConflict),
        "应为重命名冲突，实际 {err:?}"
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"occupied", "已有文件不能被覆盖");
}

/// dry_run 不落盘。
#[test]
fn dry_run_does_not_write() {
    let (_dir, file) = copy("t.flac");
    let before = std::fs::read(&file).unwrap();
    let req = WriteRequest {
        patch: patch(),
        dry_run: true,
        ..Default::default()
    };
    let report = tags::write(&file, &req, &CoverAction::Keep).unwrap();
    assert!(report.dry_run);
    assert!(
        !report.written.is_empty() || !report.unchanged.is_empty(),
        "dry_run 应给出将发生的变更"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before, "文件不应被修改");
}

/// 非标准歌词帧（网易云风格的 `TXXX:lyrics`）要能读出来；写入时换成 `USLT`，
/// 否则清空歌词后旧帧会被回退读取重新读出来。
#[test]
fn nonstandard_txxx_lyrics() {
    let (_dir, file) = copy("t.mp3");
    let old_lrc = "[00:01.00]旧歌词";

    // 手工拼一个带 `TXXX:lyrics` 的 ID3v2 头，替换掉 fixture 自带的标签
    let mut id3 = lofty::id3::v2::Id3v2Tag::new();
    id3.insert_user_text("lyrics".into(), old_lrc.into());
    let mut head = Vec::new();
    id3.dump_to(&mut head, WriteOptions::default()).unwrap();
    head.extend_from_slice(strip_id3(&std::fs::read(&file).unwrap()));
    std::fs::write(&file, &head).unwrap();

    // 1) 读取侧兜底
    assert_eq!(
        tags::read(&file).unwrap().tags.lyrics.as_deref(),
        Some(old_lrc),
        "应能从 TXXX:lyrics 读到歌词"
    );

    // 2) 写入侧迁移：warnings 里要有提示，内容要能读回来
    let req = WriteRequest {
        patch: TagPatch {
            lyrics: FieldValue::Set("[00:02.00]新歌词".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let report = tags::write(&file, &req, &CoverAction::Keep).unwrap();
    assert!(
        report.warnings.iter().any(|w| w.contains("TXXX")),
        "应告知已迁移旧帧，实际 {:?}",
        report.warnings
    );
    assert_eq!(
        tags::read(&file).unwrap().tags.lyrics.as_deref(),
        Some("[00:02.00]新歌词")
    );

    // 3) 清空必须真的清空，旧帧不能让它复活
    let req = WriteRequest {
        patch: TagPatch {
            lyrics: FieldValue::Clear,
            ..Default::default()
        },
        ..Default::default()
    };
    tags::write(&file, &req, &CoverAction::Keep).unwrap();
    assert!(
        tags::read(&file).unwrap().tags.lyrics.is_none(),
        "清空后不应再读到旧歌词"
    );
}

/// FLAC 开头的非标准 ID3v2 块：写入时应把 Vorbis 缺的字段搬过去，再整块剥掉。
#[test]
fn flac_strips_stray_id3() {
    let (_dir, file) = copy("t.flac");
    let audio = std::fs::read(&file).unwrap();

    // 拼 `<ID3v2 带 album/date> + 原 flac>`：模拟网易云等工具产生的文件
    let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::Id3v2);
    tag.set_album("Best Of 某合集".to_string());
    tag.insert_text(lofty::tag::ItemKey::RecordingDate, "2016-10-20".to_string());
    let mut head = Vec::new();
    lofty::id3::v2::Id3v2Tag::from(tag)
        .dump_to(&mut head, WriteOptions::default())
        .unwrap();
    head.extend_from_slice(&audio);
    std::fs::write(&file, &head).unwrap();
    assert!(std::fs::read(&file).unwrap().starts_with(b"ID3"));
    let tags_before = tags::read(&file).unwrap();
    assert!(
        tags_before.warnings.iter().any(|w| w.contains("ID3v2")),
        "读取时也应提示非标准 ID3v2 块，实际 {:?}",
        tags_before.warnings
    );

    // dry_run：只说不做
    let req = WriteRequest {
        patch: TagPatch {
            genre: FieldValue::Set(Multi(vec!["Dance".into()])),
            ..Default::default()
        },
        dry_run: true,
        ..Default::default()
    };
    let report = tags::write(&file, &req, &CoverAction::Keep).unwrap();
    assert!(
        report.warnings.iter().any(|w| w.contains("dry_run")),
        "dry_run 应预告剥离，实际 {:?}",
        report.warnings
    );
    assert!(
        std::fs::read(&file).unwrap().starts_with(b"ID3"),
        "dry_run 不应改动文件"
    );

    // 真写：迁移 + 剥离
    let req = WriteRequest {
        dry_run: false,
        ..req
    };
    let report = tags::write(&file, &req, &CoverAction::Keep).unwrap();
    assert!(
        report.warnings.iter().any(|w| w.contains("剥离")),
        "应报告已剥离，实际 {:?}",
        report.warnings
    );
    assert!(
        !std::fs::read(&file).unwrap().starts_with(b"ID3"),
        "ID3v2 前缀应已删除"
    );
    let set = tags::read(&file).unwrap().tags;
    assert_eq!(set.album.as_deref(), Some("Best Of 某合集"), "album 应被迁移");
    assert_eq!(set.date.as_deref(), Some("2016-10-20"), "date 应被迁移");
    assert_eq!(set.genre, vec!["Dance".to_string()], "用户指定的字段照写");

    // 再写一次不应再报剥离（已经没有了）
    let report = tags::write(&file, &req, &CoverAction::Keep).unwrap();
    assert!(
        !report.warnings.iter().any(|w| w.contains("剥离")),
        "没有 ID3v2 块时不该报剥离"
    );
}

/// FLAC 写入后的元数据块收尾：PADDING 收到最后、只留一块，且元数据区总长不变（D31）。
#[test]
fn flac_metadata_blocks_are_normalized() {
    let (_dir, file) = copy("t.flac");
    let before = flac_meta(&file);
    assert_eq!(before.types.last(), Some(&1), "fixture 应该是 PADDING 最后");

    let req = WriteRequest {
        patch: TagPatch {
            title: FieldValue::Set("新标题".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    tags::write(&file, &req, &CoverAction::Keep).unwrap();
    let once = flac_meta(&file);
    assert_eq!(
        once.types.iter().filter(|t| **t == 1).count(),
        1,
        "应只有一块 PADDING，实际 {:?}",
        once.types
    );
    assert_eq!(once.types.last(), Some(&1), "PADDING 应在最后，实际 {:?}", once.types);
    assert_eq!(once.total, before.total, "元数据区总长应保持不变");
    assert!(once.padding > 0 && once.padding < before.padding, "差值应由 PADDING 吸收");

    // 再写一次（标签更长）：文件不应再长大
    let size_once = std::fs::metadata(&file).unwrap().len();
    let req = WriteRequest {
        patch: TagPatch {
            album: FieldValue::Set("一个很长很长很长的专辑名字用来测试 padding 复用".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    tags::write(&file, &req, &CoverAction::Keep).unwrap();
    let twice = flac_meta(&file);
    assert_eq!(twice.total, before.total, "元数据区总长仍然不变");
    assert_eq!(std::fs::metadata(&file).unwrap().len(), size_once, "文件大小不应再变");
    assert_eq!(twice.types.last(), Some(&1));
}

/// 读出 FLAC 的元数据块类型、元数据区总长（含 `fLaC`）、PADDING 长度。
fn flac_meta(path: &Path) -> FlacMeta {
    let bytes = std::fs::read(path).unwrap();
    let start = if bytes.starts_with(b"ID3") {
        let size = (usize::from(bytes[6] & 0x7f) << 21)
            | (usize::from(bytes[7] & 0x7f) << 14)
            | (usize::from(bytes[8] & 0x7f) << 7)
            | usize::from(bytes[9] & 0x7f);
        10 + size
    } else {
        0
    };
    assert_eq!(&bytes[start..start + 4], b"fLaC");
    let mut pos = start + 4;
    let mut meta = FlacMeta::default();
    loop {
        let h = &bytes[pos..pos + 4];
        let ty = h[0] & 0x7f;
        let len = (usize::from(h[1]) << 16) | (usize::from(h[2]) << 8) | usize::from(h[3]);
        meta.types.push(ty);
        if ty == 1 {
            meta.padding = len as u64;
        }
        pos += 4 + len;
        if h[0] & 0x80 != 0 {
            break;
        }
    }
    meta.total = (pos - start) as u64;
    meta
}

#[derive(Default)]
struct FlacMeta {
    types: Vec<u8>,
    total: u64,
    padding: u64,
}

/// 去掉文件头的 ID3v2 标签，只剩音频数据。
fn strip_id3(bytes: &[u8]) -> &[u8] {
    if !bytes.starts_with(b"ID3") {
        return bytes;
    }
    let size = (usize::from(bytes[6] & 0x7f) << 21)
        | (usize::from(bytes[7] & 0x7f) << 14)
        | (usize::from(bytes[8] & 0x7f) << 7)
        | usize::from(bytes[9] & 0x7f);
    let footer = if bytes[5] & 0x10 != 0 { 10 } else { 0 };
    &bytes[10 + size + footer..]
}

/// 不支持的后缀直接拒绝。
#[test]
fn unsupported_format_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("x.tta");
    std::fs::write(&f, b"not audio").unwrap();
    let req = WriteRequest {
        patch: patch(),
        ..Default::default()
    };
    assert!(matches!(
        tags::write(&f, &req, &CoverAction::Keep),
        Err(mtw_core::CoreError::UnsupportedFormat)
    ));
    assert!(matches!(
        tags::read(&f),
        Err(mtw_core::CoreError::UnsupportedFormat)
    ));
}
