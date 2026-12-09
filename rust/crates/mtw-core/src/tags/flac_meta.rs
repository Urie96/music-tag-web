//! FLAC 元数据块规整：把 `PADDING` 收到最后，并把它的长度调到让整段元数据区**总长不变**
//! （等于把 RFC 9639 §8.3 说的「预留空间」真正用起来）。
//!
//! 起因：lofty 保存标签时是「跳过旧的 VORBIS_COMMENT/PICTURE，其余块（包括 PADDING）
//! 保持原位，新的 comment/picture 追加到末尾」。于是最常见的 `STREAMINFO, VC, PADDING`
//! 会被写成 `STREAMINFO, PADDING, VC` —— RFC 9639 §8.2 允许任意顺序（只有 STREAMINFO
//! 必须在最前），所以不影响解码；但 lofty 从不复用 padding（上游 issue #445），
//! 每改一次标签文件就变长一点，padding 白占地方。
//!
//! 这里做的是写入后的收尾：读元数据区 → 去掉所有 PADDING、其余块保持原顺序 → 末尾补一块
//! PADDING 把长度补回**写入前**的总长 → 临时文件 + rename 落盘。音频字节一个不动。

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::{CoreError, Result};

const BLOCK_PADDING: u8 = 1;
/// 块长度字段只有 24 位
const MAX_BLOCK_LEN: u64 = 0x00FF_FFFF;
/// 标签变大、原地留的 padding 不够放时，仍然补一块小的给下次编辑（lofty 的默认值）
const PREFERRED_PADDING: u64 = 1024;
/// 元数据区超过这个大小就不折腾了（某些文件内嵌几十 MB 的图）
const MAX_METADATA: u64 = 64 << 20;

/// FLAC 文件头之后的元数据布局
struct Layout {
    /// `fLaC` 之前可能还有非标准 ID3v2 块，记下它的长度，重写时原样保留
    flac_start: u64,
    /// 元数据区总长（含 `fLaC`，不含 ID3 前缀）
    meta_len: u64,
    blocks: Vec<(u8, Vec<u8>)>,
}

/// 读元数据块。不是 FLAC / 读不动 / 元数据区太大 → `None`（调用方保持原样）。
fn read_layout(path: &Path) -> Option<Layout> {
    let mut file = fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();

    let mut head = [0u8; 10];
    file.read_exact(&mut head).ok()?;
    let flac_start = if &head[..3] == b"ID3" {
        let skip = crate::tags::id3_block_len(&head)?;
        if skip >= file_len {
            return None;
        }
        skip
    } else {
        0
    };

    file.seek(SeekFrom::Start(flac_start)).ok()?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).ok()?;
    if &magic != b"fLaC" {
        return None;
    }

    let mut meta_len: u64 = 4;
    let mut blocks = Vec::new();
    loop {
        let mut header = [0u8; 4];
        file.read_exact(&mut header).ok()?;
        let last = header[0] & 0x80 != 0;
        let ty = header[0] & 0x7f;
        let len = (u64::from(header[1]) << 16) | (u64::from(header[2]) << 8) | u64::from(header[3]);
        meta_len += 4 + len;
        if meta_len > MAX_METADATA {
            return None;
        }
        let mut body = vec![0u8; len as usize];
        file.read_exact(&mut body).ok()?;
        blocks.push((ty, body));
        if last {
            break;
        }
    }

    Some(Layout {
        flac_start,
        meta_len,
        blocks,
    })
}

/// 当前元数据区总长（含 `fLaC`，不含 ID3 前缀）。写标签**之前**取一次，
/// 写完用它当目标长度，让 padding 吸收差值。
pub(crate) fn metadata_len(path: &Path) -> Option<u64> {
    read_layout(path).map(|l| l.meta_len)
}

/// 规整块顺序，并把元数据区总长拉回 `target_len`（`None` = 保持当前长度不变，只排序）。
/// 布局已经对、padding 也刚好时什么都不做（不重写文件）。
pub(crate) fn normalize(path: &Path, target_len: Option<u64>) -> Result<()> {
    let Some(layout) = read_layout(path) else {
        return Ok(());
    };

    // 去掉所有 PADDING，其余块保持原相对顺序（STREAMINFO 本来就第一）
    let kept: Vec<(u8, Vec<u8>)> = layout
        .blocks
        .iter()
        .filter(|(ty, _)| *ty != BLOCK_PADDING)
        .cloned()
        .collect();
    let kept_len: u64 = 4 + kept.iter().map(|(_, b)| 4 + b.len() as u64).sum::<u64>();

    // 目标长度 - 保留下来的块 = 该留多少 padding（还要 4 字节块头）。
    // 放不下（标签长大了）或正好放满时，补一块 PREFERRED_PADDING 给下次编辑用。
    let target = target_len.unwrap_or(layout.meta_len);
    let pad_len = match target.saturating_sub(kept_len).saturating_sub(4) {
        0 => PREFERRED_PADDING.min(MAX_BLOCK_LEN),
        n => n.min(MAX_BLOCK_LEN),
    };
    let pad_len = Some(pad_len);

    // 先在内存里拼出新元数据区，和磁盘上的逐字节比较 —— 一样就说明不用动文件
    let new_meta = encode(&kept, pad_len);
    let mut old_meta = vec![0u8; layout.meta_len as usize];
    {
        let mut file = fs::File::open(path)?;
        file.seek(SeekFrom::Start(layout.flac_start))?;
        file.read_exact(&mut old_meta)?;
    }
    if new_meta == old_meta {
        return Ok(());
    }

    let audio_start = layout.flac_start + layout.meta_len;
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| CoreError::TagWrite("路径没有文件名".into()))?;
    let tmp = dir.join(format!(".{}.meta", name.to_string_lossy()));
    let result = rewrite(path, &tmp, layout.flac_start, audio_start, &new_meta);
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn encode(kept: &[(u8, Vec<u8>)], pad_len: Option<u64>) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        4 + kept.iter().map(|(_, b)| 4 + b.len()).sum::<usize>() + pad_len.map_or(0, |n| 4 + n as usize),
    );
    out.extend_from_slice(b"fLaC");
    for (i, (ty, body)) in kept.iter().enumerate() {
        let last = pad_len.is_none() && i + 1 == kept.len();
        write_block_header(&mut out, *ty, body.len() as u64, last);
        out.extend_from_slice(body);
    }
    if let Some(n) = pad_len {
        write_block_header(&mut out, BLOCK_PADDING, n, true);
        out.resize(out.len() + n as usize, 0);
    }
    out
}

fn rewrite(path: &Path, tmp: &Path, flac_start: u64, audio_start: u64, meta: &[u8]) -> Result<()> {
    let mut src = fs::File::open(path)?;
    let perms = src.metadata()?.permissions();
    {
        let mut dst = fs::File::create(tmp)?;
        // 1) 非标准 ID3v2 前缀原样搬过去
        if flac_start > 0 {
            std::io::copy(&mut (&mut src).take(flac_start), &mut dst)?;
        }
        // 2) 规整后的元数据区
        dst.write_all(meta)?;
        // 3) 音频字节原样跟后面
        src.seek(SeekFrom::Start(audio_start))?;
        std::io::copy(&mut src, &mut dst)?;
        dst.flush()?;
    }
    fs::set_permissions(tmp, perms)?;
    if fs::rename(tmp, path).is_err() {
        let _ = fs::remove_file(tmp);
        return Err(CoreError::TagWrite("规整 FLAC 元数据块时替换文件失败".into()));
    }
    Ok(())
}

fn write_block_header(out: &mut impl Write, ty: u8, len: u64, last: bool) {
    debug_assert!(len <= MAX_BLOCK_LEN);
    let len = len.min(MAX_BLOCK_LEN) as u32;
    let _ = out.write_all(&[
        ty | if last { 0x80 } else { 0 },
        (len >> 16) as u8,
        (len >> 8) as u8,
        len as u8,
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(ty: u8, len: usize) -> (u8, Vec<u8>) {
        // PADDING 的内容必须全 0（RFC 9639 §8.3），其余块的字节内容不重要
        let body = if ty == BLOCK_PADDING {
            vec![0u8; len]
        } else {
            (0..len).map(|i| i as u8).collect()
        };
        (ty, body)
    }

    /// 造一个 FLAC：可选 ID3v2 前缀 + 块 + 假音频
    fn build(blocks: &[(u8, Vec<u8>)], audio: &[u8], id3: usize) -> Vec<u8> {
        let mut out = Vec::new();
        if id3 > 0 {
            assert!(id3 >= 10);
            let size = (id3 - 10) as u32;
            out.extend_from_slice(b"ID3\x03\x00\x00");
            out.extend_from_slice(&[
                ((size >> 21) & 0x7f) as u8,
                ((size >> 14) & 0x7f) as u8,
                ((size >> 7) & 0x7f) as u8,
                (size & 0x7f) as u8,
            ]);
            out.resize(id3, 0);
        }
        out.extend_from_slice(&encode(blocks, None));
        out.extend_from_slice(audio);
        out
    }

    /// 读回块类型与块长度（含 audio 起点）
    fn parse(bytes: &[u8]) -> (Vec<(u8, usize)>, usize) {
        let flac = if bytes.starts_with(b"ID3") {
            let mut head = [0u8; 10];
            head.copy_from_slice(&bytes[..10]);
            usize::try_from(crate::tags::id3_block_len(&head).expect("ID3 头")).unwrap()
        } else {
            0
        };
        assert_eq!(&bytes[flac..flac + 4], b"fLaC");
        let mut pos = flac + 4;
        let mut blocks = Vec::new();
        loop {
            let h = &bytes[pos..pos + 4];
            let last = h[0] & 0x80 != 0;
            let ty = h[0] & 0x7f;
            let len = (usize::from(h[1]) << 16) | (usize::from(h[2]) << 8) | usize::from(h[3]);
            blocks.push((ty, len));
            pos += 4 + len;
            if last {
                break;
            }
        }
        (blocks, pos)
    }

    fn meta_len(bytes: &[u8]) -> usize {
        let flac = if bytes.starts_with(b"ID3") {
            let mut head = [0u8; 10];
            head.copy_from_slice(&bytes[..10]);
            usize::try_from(crate::tags::id3_block_len(&head).unwrap()).unwrap()
        } else {
            0
        };
        parse(bytes).1 - flac
    }

    fn tmp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("mtw-meta-{name}-{}.flac", std::process::id()));
        fs::write(&p, bytes).expect("写临时文件");
        p
    }

    fn types(bytes: &[u8]) -> Vec<u8> {
        parse(bytes).0.iter().map(|(t, _)| *t).collect()
    }

    const AUDIO: &[u8] = b"\xff\xf8AUDIOBYTES....";

    #[test]
    fn padding_moves_to_end_and_absorbs_growth() {
        // lofty 写出来的形态：tag 变大了 36 B，PADDING 还夹在中间
        let src = build(&[block(0, 34), block(1, 512), block(4, 76), block(6, 100)], AUDIO, 0);
        let target = (meta_len(&src) - 36) as u64;
        let p = tmp("move", &src);
        normalize(&p, Some(target)).unwrap();
        let out = fs::read(&p).unwrap();
        fs::remove_file(&p).ok();

        assert_eq!(types(&out), vec![0, 4, 6, 1], "STREAMINFO, VC, PICTURE, PADDING");
        assert_eq!(meta_len(&out) as u64, target, "元数据区拉回写入前的长度");
        assert_eq!(parse(&out).0.last().unwrap().1, 512 - 36, "差值由 PADDING 吸收");
        assert_eq!(&out[parse(&out).1..], AUDIO, "音频字节没动");
    }

    #[test]
    fn merges_multiple_paddings() {
        let src = build(
            &[block(0, 34), block(1, 100), block(3, 50), block(1, 60), block(4, 40)],
            AUDIO,
            0,
        );
        let target = meta_len(&src) as u64;
        let p = tmp("multi", &src);
        normalize(&p, Some(target)).unwrap();
        let out = fs::read(&p).unwrap();
        fs::remove_file(&p).ok();

        assert_eq!(types(&out), vec![0, 3, 4, 1]);
        assert_eq!(meta_len(&out) as u64, target);
        assert_eq!(&out[parse(&out).1..], AUDIO);
    }

    #[test]
    fn noop_when_layout_is_already_right() {
        let src = build(&[block(0, 34), block(4, 40), block(1, 512)], AUDIO, 0);
        let target = meta_len(&src) as u64;
        let p = tmp("noop", &src);
        normalize(&p, Some(target)).unwrap();
        let out = fs::read(&p).unwrap();
        fs::remove_file(&p).ok();
        assert_eq!(out, src, "已经规整的文件不该被重写");
    }

    #[test]
    fn shrinks_padding_when_target_is_smaller_than_content() {
        // 目标比现有内容还小（标签长大了）：padding 补到 PREFERRED 给下次用
        let src = build(&[block(0, 34), block(4, 40), block(1, 4)], AUDIO, 0);
        let target = (meta_len(&src) - 8) as u64;
        let p = tmp("shrink", &src);
        normalize(&p, Some(target)).unwrap();
        let out = fs::read(&p).unwrap();
        fs::remove_file(&p).ok();

        assert_eq!(types(&out), vec![0, 4, 1]);
        assert_eq!(parse(&out).0.last().unwrap().1 as u64, PREFERRED_PADDING);
        assert_eq!(&out[parse(&out).1..], AUDIO);
    }

    #[test]
    fn grows_when_tag_does_not_fit() {
        // 目标比保留内容还小（标签变大了）：文件变长，但至少留一块 padding
        let src = build(&[block(0, 34), block(4, 40), block(1, 100)], AUDIO, 0);
        let p = tmp("grow", &src);
        normalize(&p, Some(50)).unwrap();
        let out = fs::read(&p).unwrap();
        fs::remove_file(&p).ok();

        let kept = 4 + (4 + 34) + (4 + 40);
        assert_eq!(types(&out), vec![0, 4, 1]);
        assert_eq!(meta_len(&out), kept + 4 + PREFERRED_PADDING as usize);
        assert_eq!(&out[parse(&out).1..], AUDIO);
    }

    #[test]
    fn adds_padding_when_file_has_none() {
        let src = build(&[block(0, 34), block(4, 40)], AUDIO, 0);
        let p = tmp("nopad", &src);
        normalize(&p, metadata_len(&p)).unwrap();
        let out = fs::read(&p).unwrap();
        fs::remove_file(&p).ok();

        assert_eq!(types(&out), vec![0, 4, 1]);
        assert_eq!(parse(&out).0.last().unwrap().1 as u64, PREFERRED_PADDING);
        assert_eq!(&out[parse(&out).1..], AUDIO);
    }

    #[test]
    fn keeps_nonstandard_id3_prefix() {
        let src = build(&[block(0, 34), block(1, 64), block(4, 40)], AUDIO, 32);
        let target = meta_len(&src) as u64;
        let p = tmp("id3", &src);
        normalize(&p, Some(target)).unwrap();
        let out = fs::read(&p).unwrap();
        fs::remove_file(&p).ok();

        assert_eq!(&out[..3], b"ID3", "ID3 前缀原样保留");
        assert_eq!(types(&out), vec![0, 4, 1]);
        assert_eq!(meta_len(&out) as u64, target);
        assert_eq!(&out[parse(&out).1..], AUDIO);
    }
}
