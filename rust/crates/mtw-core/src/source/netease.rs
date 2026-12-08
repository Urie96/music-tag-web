//! 网易云音乐。实测（2026-08）：
//! * 搜索 `/api/search/get/web`（不需要 weapi 加密；`/api/cloudsearch/pc` 会返回 -462 风控）
//! * 该接口的 `album.picUrl` 为 null → 用 `/api/song/detail?ids=[...]` 批量补封面
//! * 歌词 `/api/song/lyric`

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{json, urlencode, Candidate, Lyric, Query, Source, HTTP};
use crate::error::{CoreError, Result};

const BASE: &str = "https://music.163.com";

/// 网易云明文接口在短时间高频请求后会返回「200 但 songs 为空」，
/// 音源侧做 1.2s 最小间隔的自我限速（单用户场景足够，也避免撞风控）。
static LAST_CALL: Mutex<Option<Instant>> = Mutex::new(None);
const MIN_INTERVAL: Duration = Duration::from_millis(1200);

async fn throttle() {
    let wait = {
        let last = LAST_CALL.lock().ok().and_then(|g| *g);
        match last {
            Some(t) => MIN_INTERVAL.saturating_sub(t.elapsed()),
            None => Duration::ZERO,
        }
    };
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
    if let Ok(mut g) = LAST_CALL.lock() {
        *g = Some(Instant::now());
    }
}

fn headers(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    req.header(reqwest::header::REFERER, "https://music.163.com/")
        .header(reqwest::header::ORIGIN, "https://music.163.com")
}

/// weapi 加密搜索（与原 Django 实现一致，稳定性明显好于明文接口）
async fn weapi_search(text: &str, limit: usize) -> Result<Vec<Candidate>> {
    let payload = serde_json::json!({
        "s": text,
        "type": "1",
        "limit": limit.clamp(1, 30).to_string(),
        "offset": "0",
        "csrf_token": "",
    });
    let (params, enc_sec_key) = weapi(&payload);
    let resp = headers(HTTP.post(format!("{BASE}/weapi/cloudsearch/get/web")))
        .form(&[("params", params), ("encSecKey", enc_sec_key)])
        .send()
        .await
        .map_err(http_err)?;
    let status = resp.status();
    let raw = resp
        .text()
        .await
        .map_err(|e| CoreError::SourceError(format!("读取网易云响应失败: {e}")))?;
    if !status.is_success() {
        return Err(CoreError::SourceError(format!(
            "网易云 HTTP {status}: {}",
            raw.chars().take(120).collect::<String>()
        )));
    }
    let body: Value = serde_json::from_str(&raw)
        .map_err(|e| CoreError::SourceError(format!("网易云响应不是 JSON: {e}")))?;
    let code = body.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code != 200 {
        return Err(CoreError::SourceError(format!(
            "网易云返回 code={code}: {}",
            raw.chars().take(120).collect::<String>()
        )));
    }
    let songs = body
        .get("result")
        .and_then(|r| r.get("songs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    Ok(songs
        .iter()
        .map(|s| {
            let id = s.get("id").and_then(Value::as_i64).unwrap_or(0).to_string();
            let mut c = Candidate::new(Source::Netease, id);
            c.title = s.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            c.artist = s
                .get("ar")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("name").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let al = s.get("al");
            c.album = al
                .and_then(|a| a.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            c.cover_url = al
                .and_then(|a| a.get("picUrl"))
                .and_then(Value::as_str)
                .map(str::to_string);
            c.duration_ms = s.get("dt").and_then(Value::as_u64);
            c.year = al
                .and_then(|a| a.get("picUrl"))
                .and(Option::None) // 占位，cloudsearch 不给年份
                .or(None);
            c
        })
        .collect())
}

pub async fn search(query: &Query, limit: usize) -> Result<Vec<Candidate>> {
    // 网易云这个明文接口有偶发「返回 200 但 songs 为空」的风控行为，
    // 用「歌手+标题」→「仅标题」两次尝试提升命中率（实测仍会偶发全空，多源兜底才是根本）
    // 1) 优先 weapi（与旧实现一致）
    let weapi_err = match weapi_search(&query.text(), limit).await {
        Ok(items) if !items.is_empty() => return Ok(items),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!("网易云 weapi 失败，回退明文接口: {e}");
            Some(e)
        }
    };
    // 2) 回退明文接口；它也会偶发「200 但空」，再退回只搜标题
    let mut items = search_once(&query.text(), limit).await?;
    if items.is_empty() && query.text() != query.title {
        tokio::time::sleep(Duration::from_millis(300)).await;
        items = search_once(&query.title, limit).await?;
    }
    // 3) 两条路都空且 weapi 报过错 → 把真实原因上报（不伪装成“无结果”）
    if items.is_empty() {
        if let Some(e) = weapi_err {
            return Err(e);
        }
    }
    Ok(items)
}

async fn search_once(text: &str, limit: usize) -> Result<Vec<Candidate>> {
    throttle().await;
    let url = format!(
        "{BASE}/api/search/get/web?s={}&type=1&limit={}&offset=0",
        urlencode(text),
        limit.clamp(1, 30)
    );
    let resp = headers(HTTP.get(&url)).send().await.map_err(http_err)?;
    let status = resp.status();
    let raw = resp
        .text()
        .await
        .map_err(|e| CoreError::SourceError(format!("读取网易云响应失败: {e}")))?;
    if !status.is_success() {
        return Err(CoreError::SourceError(format!(
            "网易云 HTTP {status}: {}",
            raw.chars().take(120).collect::<String>()
        )));
    }
    let body: Value = serde_json::from_str(&raw).map_err(|e| {
        CoreError::SourceError(format!(
            "网易云响应不是 JSON: {e}: {}",
            raw.chars().take(120).collect::<String>()
        ))
    })?;

    let songs = body
        .get("result")
        .and_then(|r| r.get("songs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut items: Vec<Candidate> = songs
        .iter()
        .map(|s| {
            let id = s.get("id").and_then(Value::as_i64).unwrap_or(0).to_string();
            let mut c = Candidate::new(Source::Netease, id);
            c.title = s
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            c.artist = names(s.get("artists"), "name");
            let album = s.get("album");
            c.album = album
                .and_then(|a| a.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            c.year = album
                .and_then(|a| a.get("publishTime"))
                .and_then(Value::as_i64)
                .filter(|ms| *ms > 0)
                .and_then(year_from_ms);
            c.duration_ms = s.get("duration").and_then(Value::as_u64);
            c.cover_url = album
                .and_then(|a| a.get("picUrl"))
                .and_then(Value::as_str)
                .map(str::to_string);
            c
        })
        .collect();

    fill_covers(&mut items).await;
    Ok(items)
}

/// 用 song/detail 批量补齐封面。
async fn fill_covers(items: &mut [Candidate]) {
    let ids: Vec<&str> = items
        .iter()
        .filter(|c| c.cover_url.is_none())
        .map(|c| c.source_id.as_str())
        .collect();
    if ids.is_empty() {
        return;
    }
    let list = ids
        .iter()
        .map(|id| format!("{id}"))
        .collect::<Vec<_>>()
        .join(",");
    let url = format!("{BASE}/api/song/detail?ids=%5B{list}%5D");
    let Ok(resp) = headers(HTTP.get(&url)).send().await else {
        return;
    };
    let Ok(body) = json(resp).await else { return };
    let Some(songs) = body.get("songs").and_then(Value::as_array) else {
        return;
    };
    for s in songs {
        let id = s.get("id").and_then(Value::as_i64).unwrap_or(0).to_string();
        let pic = s
            .get("album")
            .and_then(|a| a.get("picUrl"))
            .and_then(Value::as_str);
        if let Some(pic) = pic {
            for c in items.iter_mut().filter(|c| c.source_id == id) {
                c.cover_url = Some(pic.to_string());
            }
        }
    }
}

pub async fn lyric(id: &str) -> Result<Lyric> {
    let url = format!("{BASE}/api/song/lyric?id={}&lv=-1&kv=-1&tv=-1", urlencode(id));
    let resp = headers(HTTP.get(&url)).send().await.map_err(http_err)?;
    let status = resp.status();
    let raw = resp
        .text()
        .await
        .map_err(|e| CoreError::SourceError(format!("读取网易云响应失败: {e}")))?;
    if !status.is_success() {
        return Err(CoreError::SourceError(format!(
            "网易云 HTTP {status}: {}",
            raw.chars().take(120).collect::<String>()
        )));
    }
    let body: Value = serde_json::from_str(&raw).map_err(|e| {
        CoreError::SourceError(format!(
            "网易云响应不是 JSON: {e}: {}",
            raw.chars().take(120).collect::<String>()
        ))
    })?;
    let text = body
        .get("lrc")
        .and_then(|l| l.get("lyric"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if text.trim().is_empty() {
        return Err(CoreError::LyricNotFound);
    }
    Ok(Lyric {
        source: "netease",
        id: id.to_string(),
        format: "lrc",
        has_timestamps: text.contains("[00:"),
        lyrics: text,
    })
}

fn names(v: Option<&Value>, key: &str) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get(key).and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn year_from_ms(ms: i64) -> Option<u32> {
    if ms <= 0 {
        return None;
    }
    // 毫秒时间戳 → 年（用 365.2425 天的粗略换算即可，只需年份）
    let days = ms / 86_400_000;
    let mut year = 1970i64;
    let mut rest = days;
    loop {
        let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
        let len = if leap { 366 } else { 365 };
        if rest < len {
            break;
        }
        rest -= len;
        year += 1;
        if year > 3000 {
            return None;
        }
    }
    Some(year as u32)
}

fn http_err(e: reqwest::Error) -> CoreError {
    CoreError::SourceError(format!("请求网易云失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_from_publish_time() {
        // 2008-10-15 附近
        let ms = 1_223_000_000_000i64;
        assert_eq!(year_from_ms(ms), Some(2008));
        assert_eq!(year_from_ms(0), None);
    }
}
// weapi 加密（PORT: applications/utils/encrypt.py）
use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
use base64::Engine;
use num_bigint::BigUint;
use rand::RngCore;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;

const MODULUS: &str = "00e0b509f6259df8642dbc35662901477df22677ec152b5ff68ace615bb7\
b725152b3ab17a876aea8a5aa76d2e417629ec4ee341f56135fccf695280\
104e0312ecbda92557c93870114af6c9d05c4f7f0c3685b7a46bee255932\
575cce10b424d813cfe4875d3e82047b97ddef52741d546b8e289dc6935b\
3ece0462db0a22b8e7";
const NONCE: &[u8] = b"0CoJUm6Qyw8W8jud";
const IV: &[u8] = b"0102030405060708";

fn aes_cbc_b64(data: &[u8], key: &[u8]) -> String {
    let enc = Aes128CbcEnc::new(key.into(), IV.into());
    let ct = enc.encrypt_padded_vec_mut::<Pkcs7>(data);
    base64::engine::general_purpose::STANDARD.encode(ct)
}

fn rsa_encrypt(text: &[u8]) -> String {
    let mut reversed = text.to_vec();
    reversed.reverse();
    let m = BigUint::from_bytes_be(&reversed);
    let e = BigUint::from_bytes_be(&[0x01, 0x00, 0x01]);
    let n = BigUint::from_bytes_be(&hex_to_bytes(MODULUS));
    let c = m.modpow(&e, &n);
    format!("{:0>256x}", c)
}

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    let h: String = hex.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    (0..h.len() / 2)
        .map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0))
        .collect()
}

/// 返回 (params, encSecKey)
pub fn weapi(json: &serde_json::Value) -> (String, String) {
    let data = serde_json::to_vec(json).expect("序列化失败");
    let mut key_bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut key_bytes);
    let key_hex = key_bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let secret = key_hex.as_bytes()[..16].to_vec();

    let first = aes_cbc_b64(&data, NONCE);
    let params = aes_cbc_b64(first.as_bytes(), &secret);
    let enc_sec_key = rsa_encrypt(&secret);
    (params, enc_sec_key)
}
