//! ID3v2 帧级自愈（D34）。
//!
//! 现实曲库里存在**帧内容过短**的 ID3v2 标签（最常见是 2 字节的 `POPM`：规范要求
//! `email\0` + `rating` + `counter`，lofty 的下限是 6 字节）。lofty 在
//! `ParsedFrame::read` 里对这种帧直接 `FrameParseError::undersized`，**不看
//! ParsingMode**，于是整个文件报 `failed to parse Mpeg file` —— 读标签、写标签、
//! 取封面全部失效（实测 `小蓓蕾组合 - 小手拍拍.mp3`）。
//!
//! 对策：按 lofty 报错里点名的帧 ID 把坏帧摘掉，**保持标签块总长度不变**
//! （摘掉的空间用 0 填充），所以音频字节与后续偏移一个都不动。修一次之后再解析就正常了。

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::{CoreError, Result};

/// 自愈结果。
pub(crate) struct Repair {
    /// 丢弃的帧 ID（带出现次数），用于回给前端的 warning
    pub dropped: Vec<String>,
}

/// 从 lofty 的错误链里抠出被点名的帧 ID（`failed to parse frame 'POPM'`）。
pub(crate) fn frame_ids_in(err: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = err;
    while let Some(idx) = rest.find("frame '") {
        let tail = &rest[idx + "frame '".len()..];
        let Some(end) = tail.find('\'') else { break };
        let id = &tail[..end];
        // 只认 4 个大写字母/数字的合法帧 ID（v2.2 的 3 字节帧不支持）
        if id.len() == 4 && id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
            out.push(id.to_string());
        }
        rest = &tail[end..];
    }
    out.sort();
    out.dedup();
    out
}

/// 摘掉 `ids` 里的帧并原地重写标签块（总长度不变）。没有可摘的就返回 `None`。
pub(crate) fn repair_id3v2(path: &Path, ids: &[String]) -> Result<Option<Repair>> {
    if ids.is_empty() {
        return Ok(None);
    }
    let Some((header, mut frames)) = read_tag(path)? else {
        return Ok(None);
    };

    let before = frames.len();
    let mut dropped: Vec<String> = Vec::new();
    frames.retain(|(id, _)| {
        if ids.iter().any(|want| want == id) {
            dropped.push(id.clone());
            false
        } else {
            true
        }
    });
    if frames.len() == before {
        return Ok(None);
    }

    let body: Vec<u8> = frames.iter().flat_map(|(_, raw)| raw.clone()).collect();
    if body.len() > header.body_len {
        // 理论上不会发生（摘帧只会变短），保险起见不动文件
        return Ok(None);
    }
    // 保持整块长度不变：内容 + 0 填充 = 原来的 body 长度
    let mut tag = Vec::with_capacity(header.body_len + 10);
    tag.extend_from_slice(&header.raw);
    tag.extend_from_slice(&body);
    tag.resize(10 + header.body_len, 0);

    write_in_place(path, &tag)?;
    dropped.sort();
    Ok(Some(Repair { dropped }))
}

struct Header {
    /// 原样保留的 10 字节标签头（version/flags/size 都不动 → 块长度不变）
    raw: [u8; 10],
    /// 标签头之后的内容长度（不含 footer）
    body_len: usize,
}

/// 读出开头的 ID3v2 标签帧：(标签头, [(帧 ID, 整帧原始字节)])
fn read_tag(path: &Path) -> Result<Option<(Header, Vec<(String, Vec<u8>)>)>> {
    let mut file = std::fs::File::open(path)?;
    let mut head = [0u8; 10];
    if file.read_exact(&mut head).is_err() || &head[..3] != b"ID3" {
        return Ok(None);
    }
    let ver = head[3];
    let flags = head[5];
    // 只处理 v2.3 / v2.4 的普通标签：unsynchronisation（0x80）会打乱字节，
    // 有 footer（0x10）或扩展头（0x40）时块结构也不同 —— 这些一律放弃，别冒险改文件。
    if !matches!(ver, 3 | 4) || flags & (0x80 | 0x40 | 0x10) != 0 {
        return Ok(None);
    }
    let body_len = (usize::from(head[6] & 0x7f) << 21)
        | (usize::from(head[7] & 0x7f) << 14)
        | (usize::from(head[8] & 0x7f) << 7)
        | usize::from(head[9] & 0x7f);
    let mut body = vec![0u8; body_len];
    if file.read_exact(&mut body).is_err() {
        return Ok(None);
    }

    let mut frames = Vec::new();
    let mut i = 0usize;
    while i + 10 <= body.len() {
        let id = &body[i..i + 4];
        if id[0] == 0 {
            break; // padding
        }
        let size = if ver == 4 {
            (usize::from(body[i + 4] & 0x7f) << 21)
                | (usize::from(body[i + 5] & 0x7f) << 14)
                | (usize::from(body[i + 6] & 0x7f) << 7)
                | usize::from(body[i + 7] & 0x7f)
        } else {
            u32::from_be_bytes([body[i + 4], body[i + 5], body[i + 6], body[i + 7]]) as usize
        };
        if size == 0 || i + 10 + size > body.len() {
            // 结构已经不对了，后面的不敢碰：把剩余整段丢掉会让指向它的偏移错位，
            // 所以这里直接放弃修复（交给错误链报给用户）。
            return Ok(None);
        }
        frames.push((
            String::from_utf8_lossy(id).into_owned(),
            body[i..i + 10 + size].to_vec(),
        ));
        i += 10 + size;
    }
    Ok(Some((Header { raw: head, body_len }, frames)))
}

/// 同目录临时文件 + rename（与 `strip_id3_prefix` 一个套路：中途失败不会把原文件写坏）。
fn write_in_place(path: &Path, tag: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| CoreError::TagWrite("路径没有文件名".into()))?;
    let tmp = dir.join(format!(".{}.id3fix", name.to_string_lossy()));
    {
        let mut src = std::fs::File::open(path)?;
        let perms = src.metadata()?.permissions();
        src.seek(SeekFrom::Start(tag.len() as u64))?;
        let mut dst = std::fs::File::create(&tmp)?;
        dst.write_all(tag)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.flush()?;
        drop(dst);
        std::fs::set_permissions(&tmp, perms)?;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(CoreError::TagWrite("修复 ID3v2 标签时替换文件失败".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_frame_ids_from_error_chain() {
        let err = "failed to parse Mpeg file: failed to parse Id3v2 tag: \
                   failed to parse frame 'POPM': not enough data in reader (expected 6 bytes)";
        assert_eq!(frame_ids_in(err), vec!["POPM"]);
        assert!(frame_ids_in("failed to parse Mpeg file").is_empty());
        // 不合法/非 4 字节的 ID 不要
        assert!(frame_ids_in("failed to parse frame 'AB'").is_empty());
    }
}
