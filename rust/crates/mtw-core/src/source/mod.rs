//! 在线音源：网易云 / 咪咕 / 酷狗。
//!
//! 现状（2026-08 实测，见 `docs/api.md` §3.9）：
//! * 网易云：`/api/search/get/web` 搜索（无需 weapi 加密），`/api/song/detail` 补封面，`/api/song/lyric` 取词
//! * 咪咕：`MIGUM2.0/v1.0/content/search_all.do` 搜索，歌词用返回的 `lyricUrl` 直链
//! * 酷狗：`complexsearch` + MD5 签名搜索，`lyrics.kugou.com` 取词（base64 LRC）
//! * QQ音乐：**已失效**（`musicu.fcg` 需要 sign/cookie，无凭据时返回空列表），不注册为可用音源

pub mod acoustid;
pub mod kugou;
pub mod migu;
pub mod netease;

use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// 共享 HTTP 客户端。
pub static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .cookie_store(true)
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(6))
        .user_agent(UA)
        .build()
        .expect("构建 HTTP 客户端失败")
});

pub const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Netease,
    Migu,
    Kugou,
    Acoustid,
}

impl Source {
    pub fn id(self) -> &'static str {
        match self {
            Source::Netease => "netease",
            Source::Migu => "migu",
            Source::Kugou => "kugou",
            Source::Acoustid => "acoustid",
        }
    }

    pub fn display(self) -> &'static str {
        match self {
            Source::Netease => "网易云音乐",
            Source::Migu => "咪咕音乐",
            Source::Kugou => "酷狗音乐",
            Source::Acoustid => "指纹识别",
        }
    }

    pub fn can_lyric(self) -> bool {
        !matches!(self, Source::Acoustid)
    }

    /// 能否按文本搜索（指纹识别只能按文件走）。
    pub fn can_lookup(self) -> bool {
        !matches!(self, Source::Acoustid)
    }

    /// 参与批量刮削的文本音源（顺序即尝试优先级）。
    pub const TEXT: [Source; 3] = [Source::Netease, Source::Migu, Source::Kugou];

    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "netease" => Some(Source::Netease),
            "migu" => Some(Source::Migu),
            "kugou" => Some(Source::Kugou),
            "acoustid" => Some(Source::Acoustid),
            _ => None,
        }
    }

    pub const ALL: [Source; 4] = [
        Source::Netease,
        Source::Migu,
        Source::Kugou,
        Source::Acoustid,
    ];
}

/// 刮削候选（`docs/api.md` §2.5）。
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub source: &'static str,
    pub source_id: String,
    pub title: String,
    pub artist: Vec<String>,
    pub album: String,
    pub albumartist: Vec<String>,
    pub year: Option<u32>,
    pub track_number: Option<u32>,
    pub duration_ms: Option<u64>,
    /// 仅在 Acoustid 之类带 release group 类型的源上有值
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_type: Option<String>,
    pub cover_url: Option<String>,
    pub cover_thumb_url: Option<String>,
    pub has_lyric: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<i32>,
    /// 取歌词用的不透明 ID（缺省时用 `source_id`）
    pub lyric_id: String,
}

impl Candidate {
    pub fn new(source: Source, source_id: impl Into<String>) -> Self {
        let id = source_id.into();
        Self {
            source: source.id(),
            lyric_id: id.clone(),
            source_id: id,
            title: String::new(),
            artist: Vec::new(),
            album: String::new(),
            albumartist: Vec::new(),
            year: None,
            track_number: None,
            duration_ms: None,
            release_type: None,
            cover_url: None,
            cover_thumb_url: None,
            has_lyric: source.can_lyric(),
            score: None,
        }
    }
}

/// 搜索查询。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Query {
    pub title: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

impl Query {
    /// 送给平台的搜索串：有歌手时拼成「歌手 标题」更准。
    pub fn text(&self) -> String {
        match self.artist.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(a) => format!("{a} {}", self.title),
            None => self.title.clone(),
        }
    }
}

/// 歌词（`docs/api.md` §3.11）。
#[derive(Debug, Clone, Serialize)]
pub struct Lyric {
    pub source: &'static str,
    pub id: String,
    pub format: &'static str,
    pub has_timestamps: bool,
    pub lyrics: String,
}

/// 单个音源的执行结果，失败原因显式上报（D7）。
#[derive(Debug, Clone, Serialize)]
pub struct SourceReport {
    pub id: &'static str,
    pub ok: bool,
    pub count: usize,
    pub error: Option<String>,
}

/// 并发查多源；单源失败不影响整体。
pub async fn lookup(
    sources: &[Source],
    query: &Query,
    limit: usize,
) -> (Vec<Candidate>, Vec<SourceReport>) {
    let mut handles = Vec::new();
    for &s in sources {
        let q = query.clone();
        handles.push(tokio::spawn(async move {
            let r = match s {
                Source::Netease => netease::search(&q, limit).await,
                Source::Migu => migu::search(&q, limit).await,
                Source::Kugou => kugou::search(&q, limit).await,
                Source::Acoustid => Ok(Vec::new()), // 指纹只能按文件走
            };
            (s, r)
        }));
    }

    let mut results = Vec::new();
    let mut reports = Vec::new();
    for (s, handle) in sources.iter().zip(handles) {
        match handle.await {
            Ok((_, Ok(items))) => {
                reports.push(SourceReport {
                    id: s.id(),
                    ok: true,
                    count: items.len(),
                    error: None,
                });
                results.extend(items);
            }
            Ok((_, Err(e))) => reports.push(SourceReport {
                id: s.id(),
                ok: false,
                count: 0,
                error: Some(e.to_string()),
            }),
            Err(e) => reports.push(SourceReport {
                id: s.id(),
                ok: false,
                count: 0,
                error: Some(format!("任务失败: {e}")),
            }),
        }
    }
    (results, reports)
}

/// 智能刮削：多源合并后打分排序（`docs/api.md` §5.3）。
pub async fn smart(
    sources: &[Source],
    query: &Query,
    limit: usize,
) -> (Vec<Candidate>, Vec<SourceReport>) {
    let (mut items, reports) = lookup(sources, query, limit).await;
    for c in items.iter_mut() {
        c.score = Some(crate::score::total_score(
            &query.title,
            query.artist.as_deref(),
            query.album.as_deref(),
            &c.title,
            &c.artist,
            Some(c.album.as_str()),
        ));
    }
    items.retain(|c| c.score.unwrap_or(0) >= 1);
    items.sort_by(|a, b| b.score.cmp(&a.score));
    items.truncate(15);
    (items, reports)
}

/// 取歌词。
pub async fn lyric(source: Source, id: &str) -> Result<Lyric> {
    match source {
        Source::Netease => netease::lyric(id).await,
        Source::Migu => migu::lyric(id).await,
        Source::Kugou => kugou::lyric(id).await,
        Source::Acoustid => Err(CoreError::LyricUnsupported),
    }
}

// ---------------- 小工具 ----------------

/// 极简 URL 编码（query 值用）。
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 去掉平台塞进歌词里的高亮标记。
pub fn strip_em(s: &str) -> String {
    s.replace("<em>", "").replace("</em>", "")
}

pub(crate) async fn json(resp: reqwest::Response) -> Result<serde_json::Value> {
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| CoreError::SourceError(format!("读取响应失败: {e}")))?;
    if !status.is_success() {
        return Err(CoreError::SourceError(format!(
            "HTTP {status}: {}",
            text.chars().take(120).collect::<String>()
        )));
    }
    serde_json::from_str(&text).map_err(|e| {
        CoreError::SourceError(format!("响应不是 JSON: {e}: {}", text.chars().take(120).collect::<String>()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_parse() {
        assert_eq!(Source::parse("netease"), Some(Source::Netease));
        assert_eq!(Source::parse("qq"), None);
        assert_eq!(Source::TEXT.len(), 3);
        assert!(!Source::Acoustid.can_lookup());
    }

    #[test]
    fn query_text_prefers_artist() {
        let q = Query {
            title: "稻香".into(),
            artist: Some("周杰伦".into()),
            ..Default::default()
        };
        assert_eq!(q.text(), "周杰伦 稻香");
        let q2 = Query {
            title: "稻香".into(),
            artist: Some("  ".into()),
            ..Default::default()
        };
        assert_eq!(q2.text(), "稻香");
    }

    #[test]
    fn encode() {
        assert_eq!(urlencode("周 杰伦"), "%E5%91%A8%20%E6%9D%B0%E4%BC%A6");
    }
}
