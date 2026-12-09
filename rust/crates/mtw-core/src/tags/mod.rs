//! 标签读取 + 写入入口。
//!
//! 设计依据：`docs/api.md` §7.4（写入规则矩阵）、§7.5（实测记录）、D19/D20。
//! * 通用 `Tag` 层：Vorbis / ID3v2 / Mp4Ilst 读写均可用；
//! * **APEv2**：写入必须用专用 `ApeTag`（通用层丢多值与封面），封面读取同样回落专用类型。

pub mod cover;
mod flac_meta;
mod id3_repair;
mod write;

use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::id3::v2::{Frame, Id3v2Tag};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, TagType};

use crate::error::{CoreError, Result};
use crate::model::{AudioInfo, Capabilities, TagSet, Tags};

/// 支持的扩展名（`GET /meta` 的 `allow_ext`，见 D18）。
pub const ALLOW_EXT: &[&str] = &[
    "flac", "mp3", "ape", "wav", "aiff", "wv", "m4a", "ogg", "mpc", "opus", "dsf", "dff",
];

fn ext_of(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

pub fn is_supported(path: &Path) -> bool {
    ext_of(path)
        .map(|e| ALLOW_EXT.contains(&e.as_str()))
        .unwrap_or(false)
}

/// 容器对应的主标签类型。WAV/AIFF 必须用 ID3v2（§7.5：WAV 默认是 RiffInfo，AIFF 可能无标签）。
pub fn preferred_tag_type(ft: FileType) -> TagType {
    match ft {
        FileType::Ape | FileType::Mpc | FileType::WavPack => TagType::Ape,
        FileType::Mp4 => TagType::Mp4Ilst,
        FileType::Flac | FileType::Vorbis | FileType::Opus | FileType::Speex => {
            TagType::VorbisComments
        }
        _ => TagType::Id3v2,
    }
}

pub fn is_ape(ft: FileType) -> bool {
    matches!(ft, FileType::Ape | FileType::Mpc | FileType::WavPack)
}

/// 读取一个文件的全量标签（`path` 由调用方按 Library 填充）。
pub fn read(path: &Path) -> Result<Tags> {
    if !is_supported(path) {
        return Err(CoreError::UnsupportedFormat);
    }
    // 只有标签、没有音频的「空壳文件」（下载/转存不完整）：lofty 只会说
    // 「file contains an invalid frame」，对用户毫无意义，这里直接说清楚。
    let file_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if matches!(id3_prefix_len(path), Some(block) if block >= file_len) {
        return Err(CoreError::TagRead(
            "文件里没有音频数据（只有一个 ID3 标签，通常是下载/转存不完整）".into(),
        ));
    }
    let (tagged, mut warnings) = probe_with_repair(path)?;

    let ft = tagged.file_type();
    let props = tagged.properties();
    let tag = tagged
        .tag(preferred_tag_type(ft))
        .or_else(|| tagged.first_tag());

    let mtime = std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok());
    let mtime = crate::fs::fmt_time(mtime);

    let mut set = crate::model::TagSet::default();

    if let Some(tag) = tag {
        set = tag_set(tag, &mut warnings);
    }

    // FLAC 开头带 ID3v2 块是非标准的（规范里只有 Vorbis comment），写入时会剥掉
    if ft == FileType::Flac && id3_prefix_len(path).is_some() {
        warnings.push("文件开头有非标准 ID3v2 块（FLAC 只该有 Vorbis comment），写标签时会自动剥离".into());
    }

    let cover = cover::describe_any(path, ft, &tagged)?;

    Ok(Tags {
        path: String::new(),
        filename: path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        audio: AudioInfo {
            codec: Some(container_name(ft)),
            container: container_name(ft),
            lossless: is_lossless(ft),
            duration_ms: props.duration().as_millis() as u64,
            bitrate_kbps: props.audio_bitrate(),
            sample_rate: props.sample_rate(),
            bit_depth: props.bit_depth(),
            channels: props.channels(),
        },
        tags: set,
        cover,
        capabilities: Capabilities::writable(true, true),
        warnings,
        mtime,
    })
}

/// 解析容器；失败时若错误链点名了损坏的 ID3v2 帧，先摘掉再重试（D34）。
///
/// 返回 `(容器, warnings)`；`warnings` 里是修复说明，直接回给前端。
pub(crate) fn probe_with_repair(path: &Path) -> Result<(lofty::file::TaggedFile, Vec<String>)> {
    match read_tagged(path) {
        Ok(t) => Ok((t, Vec::new())),
        Err(chain) => {
            let ids = id3_repair::frame_ids_in(&chain);
            let repaired = if ids.is_empty() {
                None
            } else {
                id3_repair::repair_id3v2(path, &ids)?
            };
            let Some(repaired) = repaired else {
                return Err(CoreError::TagRead(chain));
            };
            let tagged = read_tagged(path).map_err(CoreError::TagRead)?;
            let mut dropped = repaired.dropped;
            dropped.sort();
            dropped.dedup();
            Ok((
                tagged,
                vec![format!(
                    "标签里有 {} 个损坏的帧（{}），已摘除并修复文件",
                    dropped.len(),
                    dropped.join("、")
                )],
            ))
        }
    }
}

/// `Probe` + `read`，失败时给出完整错误链（而不是只有最外层那句话）。
fn read_tagged(path: &Path) -> std::result::Result<lofty::file::TaggedFile, String> {
    let probe = Probe::open(path).map_err(|e| crate::error::chain(&e))?;
    probe.read().map_err(|e| {
        let chain = crate::error::chain(&e);
        if chain.contains("file contains an invalid frame") {
            format!("{chain}（找不到有效的 MPEG 帧：文件可能下载不完整或并不是真的 MP3）")
        } else {
            chain
        }
    })
}

/// 从具体的 `Tag` 抽成 `TagSet`（`read()` 与 FLAC 的 ID3v2 迁移共用同一套取值规则）。
fn tag_set(tag: &Tag, warnings: &mut Vec<String>) -> TagSet {
    let mut set = TagSet::default();
    set.title = tag.title().map(|s| s.to_string());
    set.artist = tag
        .get_strings(ItemKey::TrackArtist)
        .map(|s| s.to_string())
        .collect();
    set.albumartist = tag
        .get_strings(ItemKey::AlbumArtist)
        .map(|s| s.to_string())
        .collect();
    set.album = tag.album().map(|s| s.to_string());
    set.genre = tag
        .get_strings(ItemKey::Genre)
        .map(|s| s.to_string())
        .collect();
    set.comment = tag.comment().map(|s| s.to_string());
    set.lyrics = tag
        .get_string(ItemKey::Lyrics)
        .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
        .map(|s| s.to_string());
    // 网易云等 tagger 把歌词写在 `TXXX:lyrics`，不在标准 `USLT` 里
    if set.lyrics.is_none() && tag.tag_type() == TagType::Id3v2 {
        set.lyrics = extra_lyrics(tag);
    }
    set.release_type = tag
        .get_string(ItemKey::MusicBrainzReleaseType)
        .map(|s| s.to_string());
    set.language = tag.get_string(ItemKey::Language).map(|s| s.to_string());

    let (n, t) = number_pair(tag, ItemKey::TrackNumber, ItemKey::TrackTotal);
    set.track_number = n;
    set.track_total = t;
    let (n, t) = number_pair(tag, ItemKey::DiscNumber, ItemKey::DiscTotal);
    set.disc_number = n;
    set.disc_total = t;

    // 日期优先 RecordingDate；APEv2 只有 Year
    if let Some(raw) = tag.get_string(ItemKey::RecordingDate) {
        set.date = Some(raw.to_string());
        set.year = year_of(raw);
        if set.year.is_none() {
            warnings.push(format!("date 原始值 {raw:?} 无法解析出年份"));
        }
    } else if let Some(raw) = tag.get_string(ItemKey::Year) {
        set.year = year_of(raw);
        if set.year.is_none() {
            warnings.push(format!("year 原始值 {raw:?} 无法解析为整数"));
        }
    }

    // 语言缺失时按歌词猜（与旧实现一致，但显式标注来源）
    if set.language.is_none() {
        if let Some(lyrics) = set.lyrics.as_deref() {
            if let Some(lang) = detect_language(lyrics) {
                set.language = Some(lang.to_string());
                set.language_detected = true;
            }
        }
    }
    set
}

/// 从 `TXXX` 帧里取歌词；`USLT` 已经由通用 `Tag` 层覆盖，这里只兜底。
///
/// 这些帧在 `Id3v2Tag → Tag` 转换时被丢进 `companion_tag`（`GlobalOptions::
/// preserve_format_specific_items` 默认开），所以通用 `Tag` 层用 `ItemKey` 查不到；
/// 但从 `Tag` 转回 `Id3v2Tag` 会把 `companion_tag` 合并回来，于是又能看到它们。
fn extra_lyrics(tag: &Tag) -> Option<String> {
    Id3v2Tag::from(tag.clone()).into_iter().find_map(|frame| match frame {
        Frame::UserText(f) if is_lyrics_description(&f.description) => {
            let text = f.content.trim_start_matches('\u{feff}');
            (!text.trim().is_empty()).then(|| text.to_string())
        }
        _ => None,
    })
}

/// 会被当成歌词的自定义帧描述（`TXXX:<desc>`）。
///
/// 网易云等 tagger 用这样的帧代替标准的 `USLT`；lofty 的 Id3v2 映射表里没有
/// `TXXX:lyrics`，所以读写两侧都得单独处理（见 `extra_lyrics` 与 `tags::write`）。
pub(crate) const LYRICS_DESCRIPTIONS: &[&str] = &[
    "lyrics",
    "lyric",
    "unsyncedlyrics",
    "unsynced lyrics",
    "unsynchronizedlyrics",
    "unsynchronized lyrics",
    "unsynchronisedlyrics",
    "unsynchronised lyrics",
    "syncedlyrics",
];

/// 描述是否表示歌词（忽略大小写与首尾空白）。
pub(crate) fn is_lyrics_description(desc: &str) -> bool {
    let desc = desc.trim().to_ascii_lowercase();
    LYRICS_DESCRIPTIONS.contains(&desc.as_str())
}

/// 10 字节的 ID3v2 头 → 整个块占多少字节（含 header 与可选 footer）。
/// 不是 ID3v2 头（前 3 字节不是 `ID3`）时返回 `None`。
///
/// `/stream` 直出 FLAC 时也用它：`<ID3v2.3 …>fLaC` 这种非标准布局 Firefox 会拒绝，
/// 需要跳过这段前缀再送音频字节（见 `docs/api.md` §3.19、D30）。
pub fn id3_block_len(head: &[u8; 10]) -> Option<u64> {
    if &head[..3] != b"ID3" {
        return None;
    }
    let size = (u64::from(head[6] & 0x7f) << 21)
        | (u64::from(head[7] & 0x7f) << 14)
        | (u64::from(head[8] & 0x7f) << 7)
        | u64::from(head[9] & 0x7f);
    // 标志位 0x10 = 有 footer（仅 v2.4）
    let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + size + footer)
}

/// 文件开头那段 ID3v2 块占多少字节（没有就返回 `None`）。
pub(crate) fn id3_prefix_len(path: &Path) -> Option<u64> {
    use std::io::Read;
    let mut head = [0u8; 10];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    id3_block_len(&head)
}

/// FLAC 开头那段非标准 ID3v2 块的内容（规范里 FLAC 只能有 Vorbis comment）。
/// 返回 `None` 表示没有这种块；写入时先把 Vorbis 缺的字段从这儿搬过去，再剥掉整块。
pub(crate) fn flac_id3_tagset(path: &Path) -> Option<TagSet> {
    let mut file = std::fs::File::open(path).ok()?;
    let parsed = lofty::flac::FlacFile::read_from(&mut file, ParseOptions::new()).ok()?;
    let id3 = parsed.id3v2()?;
    if id3.is_empty() {
        return None;
    }
    let mut warnings = Vec::new();
    Some(tag_set(&Tag::from(id3.clone()), &mut warnings))
}

fn container_name(ft: FileType) -> String {
    match ft {
        FileType::Mpeg => "mp3",
        FileType::Flac => "flac",
        FileType::Ape => "ape",
        FileType::Wav => "wav",
        FileType::Aiff => "aiff",
        FileType::WavPack => "wv",
        FileType::Mp4 => "mp4",
        FileType::Vorbis => "ogg",
        FileType::Opus => "opus",
        FileType::Mpc => "mpc",
        FileType::Dsf => "dsf",
        FileType::Dff => "dff",
        FileType::Aac => "aac",
        FileType::Speex => "speex",
        other => return format!("{other:?}").to_ascii_lowercase(),
    }
    .to_string()
}

fn is_lossless(ft: FileType) -> bool {
    matches!(
        ft,
        FileType::Flac
            | FileType::Ape
            | FileType::WavPack
            | FileType::Mpc
            | FileType::Dsf
            | FileType::Dff
    )
}

/// "1/10" 这种写法也要拆开。
fn number_pair(
    tag: &lofty::tag::Tag,
    number_key: ItemKey,
    total_key: ItemKey,
) -> (Option<u32>, Option<u32>) {
    let raw = tag.get_string(number_key);
    let number = raw
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.trim().parse().ok());
    let mut total = tag
        .get_string(total_key)
        .and_then(|s| s.trim().parse().ok());
    if total.is_none() {
        total = raw
            .and_then(|s| s.split('/').nth(1))
            .and_then(|s| s.trim().parse().ok());
    }
    (number, total)
}

/// 从任意日期字符串里抠出 4 位年份。
pub fn year_of(s: &str) -> Option<u32> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        let w = &bytes[i..i + 4];
        if w.iter().all(u8::is_ascii_digit) {
            if let Ok(y) = s[i..i + 4].parse::<u32>() {
                if (1000..=2999).contains(&y) {
                    return Some(y);
                }
            }
        }
    }
    None
}

/// 按字符集占比判断歌词语言（旧实现 `detect_language` 的等价物）。
pub fn detect_language(text: &str) -> Option<&'static str> {
    let (mut zh, mut en, mut ja, mut ko) = (0usize, 0usize, 0usize, 0usize);
    for c in text.chars() {
        match c as u32 {
            0x4E00..=0x9FFF => zh += 1,
            0x0800..=0x4DFF => ja += 1,
            0xAC00..=0xD7A3 => ko += 1,
            _ if c.is_ascii_alphabetic() => en += 1,
            _ => {}
        }
    }
    let best = [("中文", zh), ("英文", en), ("日文", ja), ("韩文", ko)]
        .into_iter()
        .max_by_key(|(_, n)| *n)?;
    if best.1 == 0 {
        None
    } else {
        Some(best.0)
    }
}

pub use crate::model::WriteReport;
pub use write::{write, CoverAction};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_parsing() {
        assert_eq!(year_of("2008"), Some(2008));
        assert_eq!(year_of("2008-10-15"), Some(2008));
        assert_eq!(year_of("2008/10"), Some(2008));
        assert_eq!(year_of("不详"), None);
        assert_eq!(year_of("123"), None);
    }

    #[test]
    fn ext_support() {
        assert!(is_supported(Path::new("a.FLAC")));
        assert!(is_supported(Path::new("a.dff")));
        assert!(!is_supported(Path::new("a.tta")));
        assert!(!is_supported(Path::new("a.wma")));
    }

    #[test]
    fn language_detect() {
        assert_eq!(detect_language("这是中文歌词"), Some("中文"));
        assert_eq!(detect_language("hello world"), Some("英文"));
        assert_eq!(detect_language("1234"), None);
    }

    #[test]
    fn id3_block_size() {
        // syncsafe 编码：每字节只用低 7 位
        fn head(version: u8, flags: u8, size: u32) -> [u8; 10] {
            let mut h = [0u8; 10];
            h[..3].copy_from_slice(b"ID3");
            h[3] = version;
            h[5] = flags;
            for i in 0..4 {
                h[6 + i] = ((size >> (7 * (3 - i))) & 0x7f) as u8;
            }
            h
        }

        // 实测 `She.flac`：ID3v2.3 + 9121 字节标签体
        assert_eq!(id3_block_len(&head(3, 0, 9121)), Some(10 + 9121));
        // v2.4 带 footer：10 + size + 10
        assert_eq!(id3_block_len(&head(4, 0x10, 20)), Some(40));
        // 不是 ID3：`fLaC` 开头的标准文件
        assert_eq!(id3_block_len(b"fLaC\x00\x00\x00\x22\x00\x00"), None);
    }
}
