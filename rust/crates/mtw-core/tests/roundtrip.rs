//! 标签读写回环测试：覆盖 docs/api.md §7.5 实测结论。

use std::path::{Path, PathBuf};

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
