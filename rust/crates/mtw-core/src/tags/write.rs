//! 写标签实现。规则见 `docs/api.md` §7.4：
//! * 通用 `Tag` 层 + `push`：用于 Vorbis / ID3v2 / Mp4Ilst（实测多值可保留）
//! * **APEv2 必须**走专用 `ApeTag`（通用层丢多值与封面）

use std::path::{Path, PathBuf};

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::id3::v2::{Frame, Id3v2Tag};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{ItemKey, ItemValue, Tag, TagItem, TagType};

use crate::error::{CoreError, Result};
use crate::model::{CoverSpec, FieldValue, Multi, Numberish, TagPatch, TagSet, WriteReport, WriteRequest};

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

    // FLAC 里可能存在非标准的 ID3v2 前缀块（规范里 FLAC 只有 Vorbis comment）。写标签时
    // 先把 Vorbis 缺的字段搬过来，保存后再把整块剥掉 —— 否则旧 ID3 会和新写的 Vorbis
    // 互相矛盾（同一个文件两个 album），而只认 Vorbis 的播放器/工具又看不到它。
    let stray_id3 = if req.strip_id3 && ft == FileType::Flac {
        crate::tags::id3_prefix_len(path)
    } else {
        None
    };
    // FLAC 元数据区当前总长：写完后用它当目标长度，让 PADDING 吸收标签大小的变化（D31）
    let flac_meta_len = if ft == FileType::Flac {
        crate::tags::flac_meta::metadata_len(path)
    } else {
        None
    };
    let mut patch = req.patch.clone();
    if stray_id3.is_some() {
        migrate_from_stray_id3(path, &before.tags, &mut patch, &mut report);
    }

    if crate::tags::is_ape(ft) {
        ape::apply(path, ft, &patch, cover, &before.tags, &mut report)?;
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
            apply_tag(tag, &patch, cover, &before.tags, &mut report);
        }
        if !req.dry_run {
            tagged
                .save_to_path(path, WriteOptions::default())
                .map_err(|e| CoreError::TagWrite(e.to_string()))?;
        }
    }

    if let Some(skip) = stray_id3 {
        strip_id3_prefix(path, skip, req.dry_run, &mut report)?;
    }

    // FLAC：lofty 会把新 tag 块追加到已有块后面，于是 PADDING 常常落在 VORBIS_COMMENT
    // 前面，它本该在最后、并且被下一次编辑复用。保存后把块顺序整回来，并把 padding 的
    // 长度调到让元数据区总长不变（标签变大/变小都由它吸收，D31）。
    if ft == FileType::Flac && !req.dry_run {
        crate::tags::flac_meta::normalize(path, flac_meta_len)?;
    }

    // 重命名：在写标签之后、写 sidecar 之前
    let mut final_path = path.to_path_buf();
    if req.rename {
        if let Some(tpl) = patch.filename.as_set() {
            final_path = rename(path, tpl, &before.tags, &patch, req.dry_run, &mut report)?;
        }
    }

    if req.sidecar.lrc || req.sidecar.cover {
        // sidecar 也要用「写入后」的视图，否则同一次请求里新写的歌词/专辑名取不到
        sidecar(&final_path, req, cover, &overlay(&before.tags, &patch), &mut report)?;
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

    // 非标准歌词帧（`TXXX:lyrics` 等）清理：通用 `Tag` 层看不到这些帧（它们在
    // `companion_tag` 里），不删的话刚写的 `USLT` 旁边会留一份旧歌词，清空歌词时
    // 还会被回退读取重新读出来。
    if tag_type == TagType::Id3v2 && patch.lyrics.resolve().is_some() {
        drop_extra_lyrics(tag, report);
    }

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

/// 删掉 ID3v2 里非标准的歌词帧（`TXXX:lyrics` 之类）。
///
/// 通用 `Tag` 层看不到这些帧，只能先把 `Tag` 转成 `Id3v2Tag`（转换会把 lofty 藏在
/// `companion_tag` 里的原始帧合回来），摘掉匹配的帧再转回去等待保存；其余帧
/// （`neteaseid`、未知帧等）不受影响。
fn drop_extra_lyrics(tag: &mut Tag, report: &mut WriteReport) {
    let owned = std::mem::replace(tag, Tag::new(TagType::Id3v2));
    let mut id3 = Id3v2Tag::from(owned);
    let mut removed: Vec<String> = Vec::new();
    id3.retain(|frame| match frame {
        Frame::UserText(f) if crate::tags::is_lyrics_description(&f.description) => {
            removed.push(f.description.to_string());
            false
        }
        _ => true,
    });
    *tag = Tag::from(id3);
    if !removed.is_empty() {
        report
            .warnings
            .push(format!("已把非标准歌词帧 TXXX:{} 换成 USLT", removed.join(", ")));
    }
}

// ---------------- FLAC 里的非标准 ID3v2 块 ----------------

/// 把 ID3v2 块里、Vorbis 缺的字段补进本次 patch（用户明确指定的字段不覆盖）。
fn migrate_from_stray_id3(
    path: &Path,
    before: &TagSet,
    patch: &mut TagPatch,
    report: &mut WriteReport,
) {
    let Some(id3) = crate::tags::flac_id3_tagset(path) else {
        return;
    };
    let mut moved: Vec<&str> = Vec::new();

    macro_rules! text {
        ($field:ident, $label:expr, $missing:expr) => {
            if matches!(patch.$field, FieldValue::Keep) && $missing {
                if let Some(v) = id3.$field.clone() {
                    patch.$field = FieldValue::Set(v);
                    moved.push($label);
                }
            }
        };
    }
    macro_rules! multi {
        ($field:ident, $label:expr) => {
            if matches!(patch.$field, FieldValue::Keep)
                && before.$field.is_empty()
                && !id3.$field.is_empty()
            {
                patch.$field = FieldValue::Set(Multi(id3.$field.clone()));
                moved.push($label);
            }
        };
    }
    macro_rules! number {
        ($field:ident, $label:expr) => {
            if matches!(patch.$field, FieldValue::Keep) && before.$field.is_none() {
                if let Some(n) = id3.$field {
                    patch.$field = FieldValue::Set(Numberish {
                        number: Some(n),
                        total: None,
                    });
                    moved.push($label);
                }
            }
        };
    }

    text!(title, "title", before.title.is_none());
    text!(album, "album", before.album.is_none());
    text!(comment, "comment", before.comment.is_none());
    text!(lyrics, "lyrics", before.lyrics.is_none());
    text!(release_type, "release_type", before.release_type.is_none());
    // 语言：Vorbis 里只有「按歌词猜出来的」时，ID3 里的真实值优先
    if matches!(patch.language, FieldValue::Keep)
        && (before.language.is_none() || before.language_detected)
    {
        if let Some(v) = id3.language.clone() {
            patch.language = FieldValue::Set(v);
            moved.push("language");
        }
    }
    multi!(artist, "artist");
    multi!(albumartist, "albumartist");
    multi!(genre, "genre");
    number!(track_number, "track_number");
    number!(disc_number, "disc_number");

    if matches!(patch.date, FieldValue::Keep)
        && matches!(patch.year, FieldValue::Keep)
        && before.date.is_none()
        && before.year.is_none()
    {
        if let Some(d) = id3.date.clone() {
            patch.date = FieldValue::Set(d);
            moved.push("date");
        } else if let Some(y) = id3.year {
            patch.year = FieldValue::Set(Numberish {
                number: Some(y),
                total: None,
            });
            moved.push("year");
        }
    }

    if !moved.is_empty() {
        report.warnings.push(format!(
            "已把非标准 ID3v2 块里的 {} 迁移到 Vorbis comment",
            moved.join("、")
        ));
    }
}

/// 从文件里切掉开头 `skip` 字节（其余字节原样搬移，不碰音频数据）。
fn strip_id3_prefix(path: &Path, skip: u64, dry_run: bool, report: &mut WriteReport) -> Result<()> {
    if dry_run {
        report
            .warnings
            .push(format!("dry_run：将剥离非标准 ID3v2 块（{skip} 字节）"));
        return Ok(());
    }

    use std::io::{Seek, SeekFrom, Write};
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| CoreError::TagWrite("路径没有文件名".into()))?;
    // 同目录临时文件 + rename：中途失败也不会把原文件写坏
    let tmp = dir.join(format!(".{}.strip", name.to_string_lossy()));
    {
        let mut src = std::fs::File::open(path)?;
        let perms = src.metadata()?.permissions();
        src.seek(SeekFrom::Start(skip))?;
        let mut dst = std::fs::File::create(&tmp)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.flush()?;
        drop(dst);
        std::fs::set_permissions(&tmp, perms)?;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(CoreError::TagWrite("剥离 ID3v2 块时替换文件失败".into()));
    }
    report
        .warnings
        .push(format!("已剥离非标准 ID3v2 块（前缀 {skip} 字节）"));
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
