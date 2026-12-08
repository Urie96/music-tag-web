//! Acoustid 指纹识别（`docs/api.md` §3.10）。
//!
//! 两步：`fpcalc` 生成 Chromaprint 指纹 → 查 `api.acoustid.org`。
//! `fpcalc` 由 Nix 提供（`pkgs.chromaprint`），缺失时接口返回 503（`features.fingerprint=false`）。

use std::path::Path;
use std::process::Command;

use serde_json::Value;

use super::{urlencode, Candidate, Source, HTTP};
use crate::error::{CoreError, Result};

/// Acoustid 要求在 UA 里标识应用，官方给的示例 key 也可复用。
const CLIENT_KEY: &str = "cSpUJKpD";

/// `fpcalc` 是否可用。
pub fn available() -> bool {
    fpcalc_path().is_some()
}

fn fpcalc_path() -> Option<String> {
    if let Ok(p) = std::env::var("MTW_FPCALC") {
        if Path::new(&p).exists() {
            return Some(p);
        }
    }
    // 再看 PATH
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in path.split(':') {
        let candidate = Path::new(dir).join("fpcalc");
        if candidate.exists() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

/// 跑 fpcalc，返回 (duration_secs, fingerprint)。
fn fingerprint(path: &Path) -> Result<(u64, String)> {
    let exe = fpcalc_path().ok_or(CoreError::FingerprintUnavailable)?;
    let out = Command::new(exe)
        .arg("-json")
        .arg("-length")
        .arg("120")
        .arg(path)
        .output()
        .map_err(|e| CoreError::SourceError(format!("执行 fpcalc 失败: {e}")))?;
    if !out.status.success() {
        return Err(CoreError::SourceError(format!(
            "fpcalc 退出码 {:?}: {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).chars().take(200).collect::<String>()
        )));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| CoreError::SourceError(format!("fpcalc 输出无法解析: {e}")))?;
    let duration = v.get("duration").and_then(Value::as_f64).unwrap_or(0.0) as u64;
    let fp = v
        .get("fingerprint")
        .and_then(Value::as_str)
        .ok_or(CoreError::FingerprintUnavailable)?
        .to_string();
    if fp.is_empty() {
        return Err(CoreError::SourceError("fpcalc 未返回指纹".into()));
    }
    Ok((duration, fp))
}

/// 对一个文件做指纹识别，返回候选（可能为空）。
pub async fn lookup(path: &Path) -> Result<(u64, Vec<Candidate>)> {
    let (duration, fp) = fingerprint(path)?;
    let url = format!(
        "https://api.acoustid.org/v2/lookup?client={CLIENT_KEY}&meta=recordings+releasegroups&duration={duration}&fingerprint={}",
        urlencode(&fp)
    );
    let resp = HTTP
        .get(&url)
        .send()
        .await
        .map_err(|e| CoreError::SourceError(format!("请求 Acoustid 失败: {e}")))?;
    let body = super::json(resp).await?;
    let status = body.get("status").and_then(Value::as_str).unwrap_or("");
    if status != "ok" {
        let msg = body
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("未知错误");
        return Err(CoreError::SourceError(format!("Acoustid 返回错误: {msg}")));
    }

    let mut out = Vec::new();
    let Some(results) = body.get("results").and_then(Value::as_array) else {
        return Ok((duration * 1000, out));
    };
    for r in results {
        let score = r.get("score").and_then(Value::as_f64).unwrap_or(0.0);
        let Some(recordings) = r.get("recordings").and_then(Value::as_array) else {
            continue;
        };
        for rec in recordings {
            let id = rec
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if id.is_empty() {
                continue;
            }
            let mut c = Candidate::new(Source::Acoustid, id);
            c.title = rec
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            c.artist = rec
                .get("artists")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("name").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            // 取第一个 releasegroup 作为专辑名
            if let Some(rg) = rec
                .get("releasegroups")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
            {
                c.album = rg
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                c.release_type = rg
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            c.has_lyric = false;
            c.duration_ms = Some(duration * 1000);
            c.score = Some((score * 100.0).round() as i32);
            out.push(c);
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score));
    out.truncate(10);
    Ok((duration * 1000, out))
}
