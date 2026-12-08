//! 咪咕音乐。实测（2026-08）：
//! * 搜索 `MIGUM2.0/v1.0/content/search_all.do`
//! * 歌词：搜索结果里的 `lyricUrl` 是直链 LRC（旧的 `music.migu.cn/v3/api/...` 已 301 失效）
//!   因此把 `lyricUrl` 编码进 `lyric_id`（对前端不透明）

use base64::Engine;
use serde_json::Value;

use super::{json, urlencode, Candidate, Lyric, Query, Source, HTTP};
use crate::error::{CoreError, Result};

const SEARCH: &str = "https://app.c.nf.migu.cn/MIGUM2.0/v1.0/content/search_all.do";

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(s: &str) -> Option<String> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
}

pub async fn search(query: &Query, limit: usize) -> Result<Vec<Candidate>> {
    let switch = urlencode(r#"{"song":1}"#);
    let url = format!(
        "{SEARCH}?ua=Android_migu&version=5.0.1&text={}&pageNo=1&pageSize={}&searchSwitch={switch}",
        urlencode(&query.text()),
        limit.clamp(1, 30)
    );
    let body = json(
        HTTP.get(&url)
            .header(reqwest::header::REFERER, "https://music.migu.cn/")
            .send()
            .await
            .map_err(|e| CoreError::SourceError(format!("请求咪咕失败: {e}")))?,
    )
    .await?;

    let list = body
        .get("songResultData")
        .and_then(|d| d.get("result"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    Ok(list
        .iter()
        .filter_map(|s| {
            let copyright_id = s.get("copyrightId").and_then(Value::as_str)?;
            if copyright_id.is_empty() {
                return None;
            }
            let mut c = Candidate::new(Source::Migu, copyright_id);
            c.title = s
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            c.artist = names(s.get("singers"));
            c.album = s
                .get("albums")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|a| a.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            c.cover_url = pick_img(s.get("imgItems"));
            c.cover_thumb_url = c.cover_url.clone();
            // 歌词直链编码进 lyric_id
            c.lyric_id = match s.get("lyricUrl").and_then(Value::as_str) {
                Some(u) if !u.is_empty() => b64(u.as_bytes()),
                _ => {
                    c.has_lyric = false;
                    c.source_id.clone()
                }
            };
            c.duration_ms = s
                .get("duration")
                .and_then(Value::as_str)
                .and_then(|d| d.parse::<u64>().ok());
            Some(c)
        })
        .take(limit)
        .collect())
}

pub async fn lyric(id: &str) -> Result<Lyric> {
    let url = unb64(id).ok_or(CoreError::LyricNotFound)?;
    let text = HTTP
        .get(&url)
        .send()
        .await
        .map_err(|e| CoreError::SourceError(format!("下载咪咕歌词失败: {e}")))?
        .text()
        .await
        .map_err(|e| CoreError::SourceError(format!("读取咪咕歌词失败: {e}")))?;
    if text.trim().is_empty() {
        return Err(CoreError::LyricNotFound);
    }
    Ok(Lyric {
        source: "migu",
        id: id.to_string(),
        format: "lrc",
        has_timestamps: text.contains("[00:"),
        lyrics: text,
    })
}

fn names(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `imgItems` 里 `imgSizeType` 01/02/03 对应小/中/大，取最大的。
fn pick_img(v: Option<&Value>) -> Option<String> {
    let arr = v?.as_array()?;
    let mut best: Option<(u8, &str)> = None;
    for it in arr {
        let t = it.get("imgSizeType").and_then(Value::as_str).unwrap_or("00");
        let size = t.parse::<u8>().unwrap_or(0);
        if let Some(img) = it.get("img").and_then(Value::as_str) {
            if best.map(|(s, _)| size > s).unwrap_or(true) {
                best = Some((size, img));
            }
        }
    }
    best.map(|(_, u)| u.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_roundtrip() {
        let url = "https://d.musicapp.migu.cn/data/oss/resource/00/4g/x.lrc";
        assert_eq!(unb64(&b64(url.as_bytes())).as_deref(), Some(url));
    }
}
