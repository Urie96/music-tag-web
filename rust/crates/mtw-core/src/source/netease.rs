//! 网易云音乐。实测（2026-12，逐端点打 100+ 次对照）：
//! * 搜索：`/weapi/cloudsearch/pc`（**客户端端点**，与 NeteaseCloudMusicApi 一致）。
//!   旧的 `/weapi/cloudsearch/get/web` 已废，实测 0/6 成功（`50000005` 或 `-462`）——
//!   web 端改走 `st.music.163.com/encrypt-pages` 的滑块验证了，重建时不要改回去。
//! * `-462`（`verifyType:40`）是**按 IP 成波出现的风控**：一波里几乎全部请求都 -462，
//!   波与波之间几乎全部成功，一波持续 1~5 分钟。实测以下变量都**不影响**它：
//!   UA（缺失才必 462）、伪造设备 cookie、`_ntes_nuid`、NMTID（服务端下发或本地生成都一样）、
//!   Cookie 罐、`eapi` vs `weapi`、明文 vs 加密端点；唯一真死的是 `cloudsearch/get/web`。
//!   → 对策只能是一轻限速（`MIN_INTERVAL`，别把自己打进更长的波）+ 少量重试。
//! * 明文 `/api/search/get/web` 保留为备路，`album.picUrl` 为 null → 用
//!   `/api/song/detail?ids=[...]` 批量补封面
//! * 歌词 `/api/song/lyric`

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{json, urlencode, Candidate, Lyric, Query, Source, HTTP};
use crate::error::{CoreError, Result};

const BASE: &str = "https://music.163.com";

/// weapi 的尝试次数。风控是一波一波的，重试只能抓住「波刚结束」那几秒的便宜；
/// 频率上没收益，所以只加一次，不要堆成对平台的请求轰炸。
const RISK_ATTEMPTS: usize = 2;

/// 相邻两次网易云请求的最小间隔。
/// 实测 `-462` 不看间隔本身，但请求一密集就更容易进入（也更晚退出）风控波，
/// 所以留一个轻限速，主要是防自己把一波拉长。
static LAST_CALL: Mutex<Option<Instant>> = Mutex::new(None);
const MIN_INTERVAL: Duration = Duration::from_millis(600);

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

/// 网易云风控码：`-462` 人机验证、`-460` 频率限制。
fn is_risk_control(e: &CoreError) -> bool {
    match e {
        CoreError::SourceError(msg) => msg.contains("code=-462") || msg.contains("code=-460"),
        _ => false,
    }
}

/// 网易云封面转成 (原始 URL, 缩略图 URL)。
/// * 统一升到 https：前端页面是 https，留 http 只能靠浏览器 mixed-content 自动升级，
///   Firefox/`block_all_mixed_content` 下会直接空图。
/// * 缩略图用官方的 `?param=320y320` 缩放，列表里别拉原图。
fn cover_pair(url: &str) -> (String, String) {
    let full = match url.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_string(),
    };
    let sep = if full.contains('?') { '&' } else { '?' };
    let thumb = format!("{full}{sep}param=320y320");
    (full, thumb)
}

fn headers(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    req.header(reqwest::header::REFERER, "https://music.163.com/")
        .header(reqwest::header::ORIGIN, "https://music.163.com")
}

/// weapi 加密搜索。走**客户端端点** `/weapi/cloudsearch/pc`（NeteaseCloudMusicApi 同款）；
/// `/weapi/cloudsearch/get/web` 已被人机验证打死，重建时不要再改回去。
async fn weapi_search(text: &str, limit: usize) -> Result<Vec<Candidate>> {
    let payload = serde_json::json!({
        "s": text,
        "type": "1",
        "limit": limit.clamp(1, 30).to_string(),
        "offset": "0",
        "total": true,
        "csrf_token": "",
    });
    let (params, enc_sec_key) = weapi(&payload);
    throttle().await;
    let resp = headers(HTTP.post(format!("{BASE}/weapi/cloudsearch/pc")))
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
            c.title = s
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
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
            if let Some(pic) = al.and_then(|a| a.get("picUrl")).and_then(Value::as_str) {
                let (cover, thumb) = cover_pair(pic);
                c.cover_url = Some(cover);
                c.cover_thumb_url = Some(thumb);
            }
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
    let primary = query.text();
    let title_only = (primary != query.title).then(|| query.title.clone());

    // 1) weapi（客户端端点 `/weapi/cloudsearch/pc`，见文件头）
    let mut weapi_err = None;
    for attempt in 1..=RISK_ATTEMPTS {
        match weapi_search(&primary, limit).await {
            Ok(items) if !items.is_empty() => return Ok(items),
            // 平台正常返回但真没这首歌：重试无意义
            Ok(_) => break,
            Err(e) => {
                let risk = is_risk_control(&e);
                tracing::warn!(
                    "网易云 weapi 第 {attempt}/{RISK_ATTEMPTS} 次失败（风控={risk}）: {e}"
                );
                weapi_err = Some(e);
                if !risk || attempt == RISK_ATTEMPTS {
                    break;
                }
            }
        }
    }

    // 2) 回退明文接口；先「歌手+标题」，再退回只搜标题（风控波里两条都失败，就把 weapi 的错上报）
    let mut items = Vec::new();
    let mut plain_err = None;
    for (idx, text) in std::iter::once(&primary)
        .chain(title_only.as_ref())
        .enumerate()
    {
        if idx > 0 {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        match search_once(text, limit).await {
            Ok(found) if !found.is_empty() => {
                items = found;
                break;
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("网易云明文接口失败: {e}");
                plain_err = Some(e);
            }
        }
    }

    // 3) 两条路都空 → 把真实原因上报（不伪装成“无结果”，D22）
    if items.is_empty() {
        if let Some(e) = weapi_err.or(plain_err) {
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

    // 明文接口风控时也走 `code:-462`，要当成错误上报才能触发重试（D22）
    let code = body.get("code").and_then(Value::as_i64).unwrap_or(200);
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
            if let Some(pic) = album.and_then(|a| a.get("picUrl")).and_then(Value::as_str) {
                let (cover, thumb) = cover_pair(pic);
                c.cover_url = Some(cover);
                c.cover_thumb_url = Some(thumb);
            }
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
            let (cover, thumb) = cover_pair(pic);
            for c in items.iter_mut().filter(|c| c.source_id == id) {
                c.cover_url = Some(cover.clone());
                c.cover_thumb_url = Some(thumb.clone());
            }
        }
    }
}

pub async fn lyric(id: &str) -> Result<Lyric> {
    throttle().await;
    let url = format!(
        "{BASE}/api/song/lyric?id={}&lv=-1&kv=-1&tv=-1",
        urlencode(id)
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
