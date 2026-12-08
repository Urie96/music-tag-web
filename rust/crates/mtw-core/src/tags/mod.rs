//! 标签读取 + 写入入口。
//!
//! 设计依据：`docs/api.md` §7.4（写入规则矩阵）、§7.5（实测记录）、D19/D20。
//! * 通用 `Tag` 层：Vorbis / ID3v2 / Mp4Ilst 读写均可用；
//! * **APEv2**：写入必须用专用 `ApeTag`（通用层丢多值与封面），封面读取同样回落专用类型。

pub mod cover;
mod write;

use std::path::Path;

use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, TagType};

use crate::error::{CoreError, Result};
use crate::model::{AudioInfo, Capabilities, Tags};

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
    let tagged = Probe::open(path)
        .map_err(|e| CoreError::TagRead(e.to_string()))?
        .read()
        .map_err(|e| CoreError::TagRead(e.to_string()))?;

    let ft = tagged.file_type();
    let props = tagged.properties();
    let tag = tagged
        .tag(preferred_tag_type(ft))
        .or_else(|| tagged.first_tag());

    let mtime = std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok());
    let mtime = crate::fs::fmt_time(mtime);

    let mut warnings = Vec::new();
    let mut set = crate::model::TagSet::default();

    if let Some(tag) = tag {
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
}
