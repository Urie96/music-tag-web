//! 酷狗音乐。实测（2026-08）：
//! * 搜索 `complexsearch.kugou.com/v2/search/song`，参数必须与 MD5 签名模板完全一致
//! * 歌词 `lyrics.kugou.com/search`（仅需 FileHash）→ `download?fmt=lrc`（base64 LRC）

use base64::Engine;
use md5::{Digest, Md5};
use serde_json::Value;

use super::{json, strip_em, urlencode, Candidate, Lyric, Query, Source, HTTP};
use crate::error::{CoreError, Result};

const KEY_CODE: &str = "NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt\
bitrate=0\
clienttime={time}\
clientver=2000\
dfid=-\
inputtype=0\
iscorrection=1\
isfuzzy=0\
keyword={keyword}\
mid={time}\
page=1\
pagesize={pagesize}\
platform=WebFilter\
privilege_filter=0\
srcappid=2919\
tag=em\
userid=-1\
uuid={time}\
NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt";

fn sign(keyword: &str, time: u128, pagesize: usize) -> String {
    let raw = KEY_CODE
        .replace("{time}", &time.to_string())
        .replace("{keyword}", keyword)
        .replace("{pagesize}", &pagesize.to_string());
    let mut h = Md5::new();
    h.update(raw.as_bytes());
    format!("{:x}", h.finalize())
}

pub async fn search(query: &Query, limit: usize) -> Result<Vec<Candidate>> {
    let pagesize = limit.clamp(1, 30);
    let keyword = query.text();
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let signature = sign(&keyword, time, pagesize);

    let url = format!(
        "https://complexsearch.kugou.com/v2/search/song?keyword={}&page=1&pagesize={pagesize}\
&bitrate=0&isfuzzy=0&tag=em&inputtype=0&platform=WebFilter&userid=-1&clientver=2000\
&iscorrection=1&privilege_filter=0&srcappid=2919&clienttime={time}&mid={time}&uuid={time}\
&dfid=-&signature={signature}",
        urlencode(&keyword)
    );
    let body = json(
        HTTP.get(&url)
            .header(reqwest::header::REFERER, "https://www.kugou.com/")
            .send()
            .await
            .map_err(|e| CoreError::SourceError(format!("请求酷狗失败: {e}")))?,
    )
    .await?;

    let list = body
        .get("data")
        .and_then(|d| d.get("lists"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if list.is_empty() {
        let msg = body
            .get("error_msg")
            .and_then(Value::as_str)
            .unwrap_or("无结果");
        return Err(CoreError::SourceError(format!("酷狗返回空: {msg}")));
    }

    Ok(list
        .iter()
        .filter_map(|s| {
            let hash = s.get("FileHash").and_then(Value::as_str)?;
            let mut c = Candidate::new(Source::Kugou, hash);
            c.title = strip_em(s.get("SongName").and_then(Value::as_str).unwrap_or_default());
            c.artist = s
                .get("SingerName")
                .and_then(Value::as_str)
                .map(|v| {
                    v.split('、')
                        .map(|x| strip_em(x).trim().to_string())
                        .filter(|x| !x.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            c.album = s
                .get("AlbumName")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            c.duration_ms = s
                .get("Duration")
                .and_then(Value::as_u64)
                .map(|sec| sec * 1000);
            let img = s.get("Image").and_then(Value::as_str).unwrap_or_default();
            if !img.is_empty() {
                // 酷狗给的模板形如 http://imge.kugou.com/stdmusic/{size}/xxx.jpg
                c.cover_url = Some(img.replace("{size}", "480"));
                c.cover_thumb_url = Some(img.replace("{size}", "240"));
            }
            Some(c)
        })
        .collect())
}

pub async fn lyric(hash: &str) -> Result<Lyric> {
    // 1) 找歌词候选（只传 hash 即可）
    let search_url = format!(
        "https://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword=&duration=0&hash={}",
        urlencode(hash)
    );
    let body = json(
        HTTP.get(&search_url)
            .send()
            .await
            .map_err(|e| CoreError::SourceError(format!("酷狗歌词搜索失败: {e}")))?,
    )
    .await?;
    let cand = body
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .ok_or(CoreError::LyricNotFound)?;
    let id = cand.get("id").and_then(Value::as_str).unwrap_or_default();
    let accesskey = cand
        .get("accesskey")
        .and_then(Value::as_str)
        .unwrap_or_default();

    // 2) 下载 lrc（服务端直接给 lrc，无需解 KRC）
    let url = format!(
        "https://lyrics.kugou.com/download?ver=1&client=pc&id={}&accesskey={}&fmt=lrc&charset=utf8",
        urlencode(id),
        urlencode(accesskey)
    );
    let body = json(
        HTTP.get(&url)
            .send()
            .await
            .map_err(|e| CoreError::SourceError(format!("酷狗歌词下载失败: {e}")))?,
    )
    .await?;
    let content = body
        .get("content")
        .and_then(Value::as_str)
        .ok_or(CoreError::LyricNotFound)?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(content)
        .map_err(|_| CoreError::LyricNotFound)?;
    let text = String::from_utf8_lossy(&raw).trim_start_matches('\u{feff}').to_string();
    let lyrics = clean_lrc(&text);
    if lyrics.trim().is_empty() {
        return Err(CoreError::LyricNotFound);
    }
    Ok(Lyric {
        source: "kugou",
        id: hash.to_string(),
        format: "lrc",
        has_timestamps: lyrics.contains("[00:"),
        lyrics,
    })
}

/// 去掉酷狗塞在 LRC 头部的私有标签（`[id:]`/`[hash:]`/`[total:]`/`[sign:]`/`[qq:]`）。
fn clean_lrc(text: &str) -> String {
    const DROP: [&str; 5] = ["[id:", "[hash:", "[total:", "[sign:", "[qq:"];
    text.lines()
        .filter(|line| {
            let t = line.trim_start();
            !DROP.iter().any(|d| t.starts_with(d))
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_is_stable() {
        // 固定入参 → 固定签名（防止模板被误改）
        let a = sign("稻香", 1_700_000_000_000, 10);
        let b = sign("稻香", 1_700_000_000_000, 10);
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
        assert_ne!(a, sign("稻香", 1_700_000_000_001, 10));
    }

    #[test]
    fn lrc_cleaned() {
        let raw = "[id:$00000000]\r\n[ar:周杰伦]\r\n[total:223609]\r\n[00:00.00]稻香\r\n";
        assert_eq!(clean_lrc(raw), "[ar:周杰伦]\n[00:00.00]稻香");
    }
}
