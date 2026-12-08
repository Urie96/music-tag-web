//! 写标签实现。规则见 `docs/api.md` §7.4：
//! * 通用 `Tag` 层 + `push`：用于 Vorbis / ID3v2 / Mp4Ilst（实测多值可保留）
//! * **APEv2 必须**走专用 `ApeTag`（通用层丢多值与封面）

use std::path::{Path, PathBuf};

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{ItemKey, ItemValue, Tag, TagItem, TagType};

use crate::error::{CoreError, Result};
use crate::model::{CoverSpec, TagPatch, TagSet, WriteReport, WriteRequest};

/// 解析后的封面动作（URL 下载 / 上传句柄解析由 API 层完成）。
#[derive(Debug, Clone)]
pub enum CoverAction {
    Keep,
    Remove,
    Set { bytes: Vec<u8>, mime: Option<String> },
}

impl From<&CoverSpec> for CoverAction {
    fn from(spec: &CoverSpec) -> Self {
        match spec {
            CoverSpec::Keep => CoverAction::Keep,
            CoverSpec::Remove => CoverAction::Remove,
            // 需要 I/O，API 层必须解析后替换
            CoverSpec::Url { .. } | CoverSpec::Upload { .. } => CoverAction::Keep,
        }
    }
}

/// 写入单个文件。`path` 是**真实绝对路径**（由 Library 解析得到）。
pub fn write(path: &Path, req: &WriteRequest, cover: &CoverAction) -> Result<WriteReport> {
    if !crate::tags::is_supported(path) {
        return Err(CoreError::UnsupportedFormat);
    }
    let before = crate::tags::read(path)?;
    let mut report = WriteReport::default();

    let mut tagged = Probe::open(path)
        .map_err(|e| CoreError::TagRead(e.to_string()))?
        .read()
        .map_err(|e| CoreError::TagRead(e.to_string()))?;
    let ft = tagged.file_type();

    if crate::tags::is_ape(ft) {
        ape::apply(path, ft, &req.patch, cover, &before.tags, &mut report)?;
    } else {
        // 借用块：先改标签，块结束后再保存
        {
            let tt = crate::tags::preferred_tag_type(ft);
            if tagged.tag(tt).is_none() {
                // WAV 主标签是 RiffInfo、AIFF 可能完全没有 → 显式插入 ID3v2（§7.4 规则 4）
                tagged.insert_tag(Tag::new(tt));
            }
            let tag = tagged
                .tag_mut(tt)
                .ok_or_else(|| CoreError::TagWrite(format!("无法创建 {tt:?} 标签")))?;
            apply_tag(tag, &req.patch, cover, &before.tags, &mut report);
        }
        if !req.dry_run {
            tagged
                .save_to_path(path, WriteOptions::default())
                .map_err(|e| CoreError::TagWrite(e.to_string()))?;
        }
    }

    // 重命名：在写标签之后、写 sidecar 之前
    let mut final_path = path.to_path_buf();
    if req.rename {
        if let Some(tpl) = req.patch.filename.as_set() {
            final_path = rename(path, tpl, &before.tags, &req.patch, req.dry_run, &mut report)?;
        }
    }

    if req.sidecar.lrc || req.sidecar.cover {
        // sidecar 也要用「写入后」的视图，否则同一次请求里新写的歌词/专辑名取不到
        sidecar(&final_path, req, cover, &overlay(&before.tags, &req.patch), &mut report)?;
    }

    report.dry_run = req.dry_run;
    Ok(report)
}

// ---------------- 通用 Tag 层写入 ----------------

fn apply_tag(
    tag: &mut Tag,
    patch: &TagPatch,
    cover: &CoverAction,
    before: &TagSet,
    report: &mut WriteReport,
) {
    let tag_type = tag.tag_type();

    text(tag, ItemKey::TrackTitle, patch.title.resolve(), before.title.as_deref(), report, "title");
    multi(tag, ItemKey::TrackArtist, patch.artist.resolve(), &before.artist, report, "artist");
    multi(tag, ItemKey::AlbumArtist, patch.albumartist.resolve(), &before.albumartist, report, "albumartist");
    text(tag, ItemKey::AlbumTitle, patch.album.resolve(), before.album.as_deref(), report, "album");
    multi(tag, ItemKey::Genre, patch.genre.resolve(), &before.genre, report, "genre");
    text(tag, ItemKey::Comment, patch.comment.resolve(), before.comment.as_deref(), report, "comment");
    text(
        tag,
        ItemKey::MusicBrainzReleaseType,
        patch.release_type.resolve(),
        before.release_type.as_deref(),
        report,
        "release_type",
    );
    text(tag, ItemKey::Language, patch.language.resolve(), before.language.as_deref(), report, "language");

    // 歌词：ID3 只能用 USLT（ItemKey::Lyrics 在 Id3v2 被拒，§7.5）
    let lyrics_key = if tag_type == TagType::Id3v2 {
        ItemKey::UnsyncLyrics
    } else {
        ItemKey::Lyrics
    };
    if patch.lyrics.resolve().is_some() {
        let other = if lyrics_key == ItemKey::Lyrics {
            ItemKey::UnsyncLyrics
        } else {
            ItemKey::Lyrics
        };
        tag.remove_key(other); // 禁止双写（D20）
    }
    text(tag, lyrics_key, patch.lyrics.resolve(), before.lyrics.as_deref(), report, "lyrics");

    // 日期/年份统一走 RecordingDate（D20 规则 2）
    let date = resolve_date(patch);
    if date.is_some() {
        tag.remove_key(ItemKey::Year);
    }
    text(tag, ItemKey::RecordingDate, date.as_ref().map(|o| o.as_ref()), before.date.as_deref(), report, "date");

    number_pair(
        tag,
        ItemKey::TrackNumber,
        ItemKey::TrackTotal,
        patch.track_number.resolve(),
        patch.track_total.resolve(),
        (before.track_number, before.track_total),
        report,
        "track",
    );
    number_pair(
        tag,
        ItemKey::DiscNumber,
        ItemKey::DiscTotal,
        patch.disc_number.resolve(),
        patch.disc_total.resolve(),
        (before.disc_number, before.disc_total),
        report,
        "disc",
    );

    match cover {
        CoverAction::Keep => {}
        CoverAction::Remove => {
            tag.remove_picture_type(PictureType::CoverFront);
            report.cleared.push("cover".into());
        }
        CoverAction::Set { bytes, mime } => {
            let pic = Picture::unchecked(bytes.clone())
                .pic_type(PictureType::CoverFront)
                .mime_type(mime_of(mime.as_deref(), bytes))
                .description("cover.jpg")
                .build();
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(pic);
            report.written.push("cover".into());
        }
    }
}

fn text(
    tag: &mut Tag,
    key: ItemKey,
    resolved: Option<Option<&String>>,
    before: Option<&str>,
    report: &mut WriteReport,
    name: &str,
) {
    let Some(value) = resolved else { return };
    match value {
        None => {
            tag.remove_key(key);
            report.cleared.push(name.into());
        }
        // 空串等价于「清空」：docs/api.md §2.3 明确 `""` 表示删除该 tag，
        // 不再写入一个空字符串项（那会让读取方拿到 Some("") 而非 None）。
        Some(v) if v.trim().is_empty() => {
            tag.remove_key(key);
            report.cleared.push(name.into());
        }
        Some(v) => {
            if before == Some(v.as_str()) {
                report.unchanged.push(name.into());
                return;
            }
            tag.remove_key(key);
            tag.push(TagItem::new(key, ItemValue::Text(v.clone())));
            report.written.push(name.into());
        }
    }
}

fn multi(
    tag: &mut Tag,
    key: ItemKey,
    resolved: Option<Option<&crate::model::Multi>>,
    before: &[String],
    report: &mut WriteReport,
    name: &str,
) {
    let Some(value) = resolved else { return };
    tag.remove_key(key);
    let Some(multi) = value else {
        report.cleared.push(name.into());
        return;
    };
    let values: Vec<&String> = multi.0.iter().filter(|s| !s.trim().is_empty()).collect();
    if values.is_empty() {
        report.cleared.push(name.into());
        return;
    }
    if values.len() == before.len() && values.iter().zip(before).all(|(a, b)| a.as_str() == b) {
        report.unchanged.push(name.into());
    } else {
        report.written.push(name.into());
    }
    for v in values {
        tag.push(TagItem::new(key, ItemValue::Text(v.clone())));
    }
}

#[allow(clippy::too_many_arguments)]
fn number_pair(
    tag: &mut Tag,
    number_key: ItemKey,
    total_key: ItemKey,
    number: Option<Option<&crate::model::Numberish>>,
    total: Option<Option<&crate::model::Numberish>>,
    (before_number, before_total): (Option<u32>, Option<u32>),
    report: &mut WriteReport,
    name: &str,
) {
    let mut new_number = number.flatten().and_then(|n| n.number).or(None);
    let mut new_total = number.flatten().and_then(|n| n.total);
    if let Some(t) = total {
        new_total = t.and_then(|n| n.number.or(n.total));
    }
    if number == Some(None) {
        tag.remove_key(number_key);
        report.cleared.push(name.into());
        return;
    }
    if new_number.is_none() && new_total.is_none() {
        return;
    }
    tag.remove_key(number_key);
    tag.remove_key(total_key);
    if let Some(n) = new_number {
        tag.push(TagItem::new(number_key, ItemValue::Text(n.to_string())));
    }
    if let Some(t) = new_total {
        tag.push(TagItem::new(total_key, ItemValue::Text(t.to_string())));
    }
    if (new_number, new_total) == (before_number, before_total) {
        report.unchanged.push(name.into());
    } else {
        report.written.push(name.into());
    }
    let _ = &mut new_number; // 显式说明此处只读
}

/// 日期/年份统一写法：只写一个 canonical 键。
fn resolve_date(patch: &TagPatch) -> Option<Option<String>> {
    if let Some(v) = patch.date.resolve() {
        return Some(v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
    }
    match patch.year.resolve() {
        None => None,
        Some(None) => Some(None),
        Some(Some(n)) => Some(n.number.or(n.total).map(|y| y.to_string())),
    }
}

fn mime_of(hint: Option<&str>, bytes: &[u8]) -> MimeType {
    match hint {
        Some("png") => MimeType::Png,
        Some("jpeg") | Some("jpg") => MimeType::Jpeg,
        Some("webp") => MimeType::Unknown("image/webp".into()),
        _ => match image::guess_format(bytes) {
            Ok(image::ImageFormat::Png) => MimeType::Png,
            Ok(image::ImageFormat::WebP) => MimeType::Unknown("image/webp".into()),
            _ => MimeType::Jpeg,
        },
    }
}

// ---------------- 重命名 ----------------

/// 把本次 patch 叠加到已有标签上，供模板取变量。
fn overlay(before: &TagSet, patch: &TagPatch) -> TagSet {
    let mut t = before.clone();
    if let Some(v) = patch.title.resolve() {
        t.title = v.cloned();
    }
    if let Some(v) = patch.artist.resolve() {
        t.artist = v.map(|m| m.0.clone()).unwrap_or_default();
    }
    if let Some(v) = patch.albumartist.resolve() {
        t.albumartist = v.map(|m| m.0.clone()).unwrap_or_default();
    }
    if let Some(v) = patch.album.resolve() {
        t.album = v.cloned();
    }
    if let Some(v) = patch.genre.resolve() {
        t.genre = v.map(|m| m.0.clone()).unwrap_or_default();
    }
    if let Some(v) = resolve_date(patch) {
        t.year = v.as_deref().and_then(crate::tags::year_of);
        t.date = v.clone();
    }
    if let Some(v) = patch.lyrics.resolve() {
        t.lyrics = v.cloned();
    }
    if let Some(v) = patch.comment.resolve() {
        t.comment = v.cloned();
    }
    if let Some(v) = patch.release_type.resolve() {
        t.release_type = v.cloned();
    }
    if let Some(v) = patch.language.resolve() {
        t.language = v.cloned();
    }
    if let Some(v) = patch.track_number.resolve() {
        t.track_number = v.and_then(|n| n.number.or(n.total));
    }
    if let Some(v) = patch.disc_number.resolve() {
        t.disc_number = v.and_then(|n| n.number.or(n.total));
    }
    t
}

fn rename(
    path: &Path,
    template: &str,
    before: &TagSet,
    patch: &TagPatch,
    dry_run: bool,
    report: &mut WriteReport,
) -> Result<PathBuf> {
    // 变量取「写入前值 + 本次 patch 覆盖」：否则同一次请求里 ${title} 会拿到旧值
    let vars = crate::template::Vars::from_tags(&overlay(before, patch), path);
    let name = crate::template::render_filename(template, &vars);
    if name.is_empty() || name == vars.filename {
        return Ok(path.to_path_buf());
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let target = dir.join(format!("{name}.{}", vars.ext));
    if target == path {
        return Ok(path.to_path_buf());
    }
    if target.exists() {
        // 绝不覆盖（D6）
        return Err(CoreError::RenameConflict);
    }
    if !dry_run {
        std::fs::rename(path, &target)?;
    }
    report.renamed_to = Some(target.to_string_lossy().into_owned());
    Ok(target)
}

// ---------------- sidecar ----------------

fn sidecar(
    path: &Path,
    req: &WriteRequest,
    cover: &CoverAction,
    before: &TagSet,
    report: &mut WriteReport,
) -> Result<()> {
    if req.sidecar.lrc {
        match before.lyrics.as_deref() {
            Some(lyrics) => {
                let lrc = path.with_extension("lrc");
                if !req.dry_run {
                    std::fs::write(&lrc, lyrics)?;
                }
                report.sidecar_written.push(
                    lrc.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                );
            }
            None => report.warnings.push("没有歌词可写入 .lrc".into()),
        }
    }
    if req.sidecar.cover {
        match cover {
            CoverAction::Set { bytes, .. } => {
                let album = before.album.clone().unwrap_or_else(|| "unknown".into());
                let safe: String = album
                    .chars()
                    .map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c })
                    .collect();
                let name = format!("cover-{safe}.jpg");
                let target = path.parent().unwrap_or(Path::new(".")).join(&name);
                if target.exists() {
                    report.warnings.push(format!("{name} 已存在，未覆盖"));
                } else {
                    if !req.dry_run {
                        std::fs::write(&target, &bytes)?;
                    }
                    report.sidecar_written.push(name);
                }
            }
            _ => report
                .warnings
                .push("本次未提供新封面，跳过 cover 文件写入".into()),
        }
    }
    Ok(())
}

// ---------------- APEv2 专用路径 ----------------

mod ape {
    use super::*;

    macro_rules! run {
        ($ty:ty, $path:expr, $apply:expr) => {{
            let mut file = std::fs::File::open($path)?;
            let mut parsed = <$ty>::read_from(&mut file, ParseOptions::new())
                .map_err(|e| CoreError::TagRead(e.to_string()))?;
            if parsed.ape().is_none() {
                parsed.set_ape(lofty::ape::ApeTag::new());
            }
            if let Some(tag) = parsed.ape_mut() {
                $apply(tag);
            }
            parsed
                .save_to_path($path, WriteOptions::default())
                .map_err(|e| CoreError::TagWrite(e.to_string()))?;
            Ok::<(), CoreError>(())
        }};
    }

    pub fn apply(
        path: &Path,
        ft: FileType,
        patch: &TagPatch,
        cover: &CoverAction,
        _before: &TagSet,
        report: &mut WriteReport,
    ) -> Result<()> {
        let mut apply = |tag: &mut lofty::ape::ApeTag| apply_ape(tag, patch, cover, report);
        match ft {
            FileType::Ape => run!(lofty::ape::ApeFile, path, apply),
            FileType::Mpc => run!(lofty::musepack::MpcFile, path, apply),
            FileType::WavPack => run!(lofty::wavpack::WavPackFile, path, apply),
            _ => Err(CoreError::UnsupportedFormat),
        }
    }

    /// APEv2 键名（实测：Title/Artist/Album/Album Artist/Genre/Year/Track/Disc/…）
    fn apply_ape(
        tag: &mut lofty::ape::ApeTag,
        patch: &TagPatch,
        cover: &CoverAction,
        report: &mut WriteReport,
    ) {
        fn set(tag: &mut lofty::ape::ApeTag, key: &str, value: Option<String>) {
            tag.remove(key);
            if let Some(v) = value {
                if let Ok(item) = lofty::ape::ApeItem::new(key.to_string(), ItemValue::Text(v)) {
                    tag.push(item);
                }
            }
        }

        if let Some(v) = patch.title.resolve() {
            set(tag, "Title", v.cloned());
            report.written.push("title".into());
        }
        if let Some(v) = patch.artist.resolve() {
            // APEv2 多值读回不可靠（lofty 只保留最后一个），按 "/" 连接（§7.4）
            set(tag, "Artist", v.map(|m| join(&m.0)));
            report.written.push("artist".into());
        }
        if let Some(v) = patch.albumartist.resolve() {
            set(tag, "Album Artist", v.map(|m| join(&m.0)));
            report.written.push("albumartist".into());
        }
        if let Some(v) = patch.album.resolve() {
            set(tag, "Album", v.cloned());
            report.written.push("album".into());
        }
        if let Some(v) = patch.genre.resolve() {
            set(tag, "Genre", v.map(|m| join(&m.0)));
            report.written.push("genre".into());
        }
        if let Some(v) = patch.comment.resolve() {
            set(tag, "Comment", v.cloned());
            report.written.push("comment".into());
        }
        if let Some(v) = resolve_date(patch) {
            set(tag, "Year", v);
            report.written.push("date".into());
        }
        if let Some(v) = patch.track_number.resolve() {
            // APEv2 只有单个 Track 键，用 "1/10" 形式带上总数
            let mut total = None;
            if let Some(t) = patch.track_total.resolve() {
                total = t.and_then(|n| n.number.or(n.total));
            }
            set(tag, "Track", v.map(|n| pair_text(n, total)));
            report.written.push("track".into());
        }
        if let Some(v) = patch.disc_number.resolve() {
            set(tag, "Disc", v.and_then(|n| n.number.or(n.total)).map(|n| n.to_string()));
            report.written.push("disc".into());
        }
        if let Some(v) = patch.lyrics.resolve() {
            set(tag, "Lyrics", v.cloned());
            report.written.push("lyrics".into());
        }
        if let Some(v) = patch.language.resolve() {
            set(tag, "LANGUAGE", v.cloned());
            report.written.push("language".into());
        }
        if let Some(v) = patch.release_type.resolve() {
            set(tag, "MUSICBRAINZ_ALBUMTYPE", v.cloned());
            report.written.push("release_type".into());
        }

        match cover {
            CoverAction::Keep => {}
            CoverAction::Remove => {
                tag.remove("Cover Art (Front)");
                report.cleared.push("cover".into());
            }
            CoverAction::Set { bytes, .. } => {
                tag.remove("Cover Art (Front)");
                let mut raw = b"cover.jpg".to_vec();
                raw.push(0);
                raw.extend_from_slice(bytes);
                match lofty::ape::ApeItem::new(
                    "Cover Art (Front)".to_string(),
                    ItemValue::Binary(raw),
                ) {
                    Ok(item) => {
                        tag.push(item);
                        report.written.push("cover".into());
                    }
                    Err(_) => report.warnings.push("APEv2 封面写入失败".into()),
                }
            }
        }
    }

    fn pair_text(n: &crate::model::Numberish, total: Option<u32>) -> String {
        match (n.number, total.or(n.total)) {
            (Some(a), Some(b)) => format!("{a}/{b}"),
            (Some(a), None) => a.to_string(),
            (None, Some(b)) => b.to_string(),
            (None, None) => String::new(),
        }
    }

    fn join(values: &[String]) -> String {
        values
            .iter()
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("/")
    }
}
