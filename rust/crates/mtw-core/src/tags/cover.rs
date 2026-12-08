//! 封面读取。APE 系列必须用专用 tag 类型（D19）。

use std::fs::File;
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType, TaggedFileExt};

use crate::error::Result;
use crate::model::CoverInfo;

/// 从容器里取出前封面原始字节。
pub fn extract(path: &Path, ft: FileType, tagged: &lofty::file::TaggedFile) -> Option<Vec<u8>> {
    // 通用层：flac/mp3/m4a/ogg/opus/wav/aiff 实测可用
    if let Some(tag) = tagged.tag(crate::tags::preferred_tag_type(ft)) {
        if let Some(pic) = tag.pictures().first() {
            return Some(pic.data().to_vec());
        }
    }
    for tag in tagged.tags() {
        if let Some(pic) = tag.pictures().first() {
            return Some(pic.data().to_vec());
        }
    }
    // APE 系列：通用层会丢图片，回落到专用类型
    if matches!(ft, FileType::Ape | FileType::Mpc | FileType::WavPack) {
        return ape_front_cover(path);
    }
    None
}

fn ape_front_cover(path: &Path) -> Option<Vec<u8>> {
    read_ape_item(path)
}

/// 读取 APEv2 的 "Cover Art (Front)"：格式为 `文件名\0图片字节`。
fn read_ape_item(path: &Path) -> Option<Vec<u8>> {
    use lofty::file::FileType as FT;
    let mut file = File::open(path).ok()?;
    let opts = ParseOptions::new();

    fn pick(tag: Option<&lofty::ape::ApeTag>) -> Option<Vec<u8>> {
        let tag = tag?;
        for key in ["Cover Art (Front)", "cover art (front)"] {
            if let Some(item) = tag.get(key) {
                if let lofty::tag::ItemValue::Binary(bytes) = item.value() {
                    // 跳过 `描述\0` 前缀
                    let data = match bytes.iter().position(|b| *b == 0) {
                        Some(idx) => &bytes[idx + 1..],
                        None => &bytes[..],
                    };
                    return Some(data.to_vec());
                }
            }
        }
        None
    }

    // 探测真实类型后走对应的专用文件类型
    let probe = lofty::probe::Probe::open(path).ok()?.guess_file_type().ok()?;
    match probe.file_type()? {
        FT::Ape => pick(lofty::ape::ApeFile::read_from(&mut file, opts).ok()?.ape()),
        FT::Mpc => pick(lofty::musepack::MpcFile::read_from(&mut file, opts).ok()?.ape()),
        FT::WavPack => {
            // WavPack 的主标签也是 APEv2
            let mut file = File::open(path).ok()?;
            let wv = lofty::wavpack::WavPackFile::read_from(&mut file, opts).ok()?;
            pick(wv.ape())
        }
        _ => None,
    }
}

/// 直接从路径取封面字节（HTTP 层用）。
pub fn load(path: &Path) -> Result<Option<Vec<u8>>> {
    let tagged = lofty::probe::Probe::open(path)
        .map_err(|e| crate::error::CoreError::TagRead(e.to_string()))?
        .read()
        .map_err(|e| crate::error::CoreError::TagRead(e.to_string()))?;
    let ft = tagged.file_type();
    Ok(extract(path, ft, &tagged))
}

/// 生成封面描述（不含 URL，URL 由 HTTP 层拼）。
pub fn describe(bytes: &[u8]) -> Result<Option<CoverInfo>> {
    use image::GenericImageView;
    let img = image::load_from_memory(bytes).map_err(|_| crate::error::CoreError::ImageInvalid)?;
    let (w, h) = img.dimensions();
    let format = image::guess_format(bytes)
        .map(|f| match f {
            image::ImageFormat::Jpeg => "jpeg",
            image::ImageFormat::Png => "png",
            image::ImageFormat::WebP => "webp",
            _ => "unknown",
        })
        .unwrap_or("unknown");
    Ok(Some(CoverInfo {
        thumb_url: String::new(),
        full_url: String::new(),
        width: w,
        height: h,
        bytes: bytes.len(),
        format: format.to_string(),
        etag: etag(bytes),
    }))
}

/// 用字节内容算 ETag（够用且不依赖 mtime）。
pub fn etag(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes.iter().step_by(7) {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("\"{}-{}\"", bytes.len(), h)
}

/// 把 `CoverSpec` 落地成可写入的动作（URL 下载 / 上传句柄读取）。
/// 单文件写入与批量写入共用这一处，避免两套语义。
pub async fn resolve(
    spec: &crate::model::CoverSpec,
    upload_dir: Option<&std::path::Path>,
) -> Result<crate::tags::write::CoverAction> {
    use crate::model::CoverSpec;
    use crate::tags::write::CoverAction;
    match spec {
        CoverSpec::Keep => Ok(CoverAction::Keep),
        CoverSpec::Remove => Ok(CoverAction::Remove),
        CoverSpec::Url { url } => {
            let bytes = download(url).await?;
            let bytes = normalize(&bytes, 2048)?;
            Ok(CoverAction::Set { bytes, mime: None })
        }
        CoverSpec::Upload { id } => {
            let safe: String = id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            let path = upload_dir
                .ok_or(crate::error::CoreError::CoverNotFound)?
                .join(safe);
            let bytes = std::fs::read(&path).map_err(|_| crate::error::CoreError::CoverNotFound)?;
            let bytes = normalize(&bytes, 2048)?;
            Ok(CoverAction::Set { bytes, mime: None })
        }
    }
}

/// 下载远端封面（平台 CDN）。
pub async fn download(url: &str) -> Result<Vec<u8>> {
    let resp = crate::source::HTTP
        .get(url)
        .send()
        .await
        .map_err(|e| crate::error::CoreError::SourceError(format!("封面下载失败: {e}")))?;
    if !resp.status().is_success() {
        return Err(crate::error::CoreError::SourceError(format!(
            "封面下载失败: HTTP {}",
            resp.status()
        )));
    }
    Ok(resp
        .bytes()
        .await
        .map_err(|e| crate::error::CoreError::SourceError(format!("封面下载失败: {e}")))?
        .to_vec())
}

/// 把任意格式封面规整成嵌入式可用的 jpeg/png：
/// webp/gif/bmp 等播放器支持差的格式一律转 jpeg（D21）。
pub fn normalize(bytes: &[u8], max_edge: u32) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let fmt = image::guess_format(bytes).map_err(|_| crate::error::CoreError::ImageInvalid)?;
    let already_ok = matches!(fmt, image::ImageFormat::Jpeg | image::ImageFormat::Png);
    let img = image::load_from_memory(bytes).map_err(|_| crate::error::CoreError::ImageInvalid)?;
    let needs_resize = img.width().max(img.height()) > max_edge;
    if already_ok && !needs_resize {
        return Ok(bytes.to_vec());
    }
    if fmt == image::ImageFormat::Png && !needs_resize {
        return Ok(bytes.to_vec());
    }
    let out_img = if needs_resize {
        img.thumbnail(max_edge, max_edge)
    } else {
        img
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
        .write_image(
            out_img.to_rgb8().as_raw(),
            out_img.width(),
            out_img.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| crate::error::CoreError::TagWrite(e.to_string()))?;
    Ok(out)
}

/// 生成缩略图（jpeg，长边 `max_edge`）。
pub fn thumbnail(bytes: &[u8], max_edge: u32) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let img = image::load_from_memory(bytes).map_err(|_| crate::error::CoreError::ImageInvalid)?;
    let thumb = if img.width().max(img.height()) > max_edge {
        img.thumbnail(max_edge, max_edge)
    } else {
        img
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .write_image(
            thumb.to_rgb8().as_raw(),
            thumb.width(),
            thumb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| crate::error::CoreError::TagWrite(e.to_string()))?;
    Ok(out)
}

/// 供 `read()` 使用：把封面字节转成 CoverInfo。
pub fn describe_any(path: &Path, ft: FileType, tagged: &lofty::file::TaggedFile) -> Result<Option<CoverInfo>> {
    match extract(path, ft, tagged) {
        Some(bytes) => describe(&bytes),
        None => Ok(None),
    }
}
