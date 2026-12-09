//! 请求/响应模型。字段名与 `docs/api.md` 一一对应。

use std::fmt;

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize};

/// 三态字段：缺省=保持、`null`=清空、有值=设置（docs/api.md §2.3）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FieldValue<T> {
    #[default]
    Keep,
    Clear,
    Set(T),
}

impl<T> FieldValue<T> {
    pub fn is_keep(&self) -> bool {
        matches!(self, FieldValue::Keep)
    }
    pub fn as_set(&self) -> Option<&T> {
        match self {
            FieldValue::Set(v) => Some(v),
            _ => None,
        }
    }
    /// 取出"要写什么"：`None` 表示不改，`Some(None)` 表示清空。
    pub fn resolve(&self) -> Option<Option<&T>> {
        match self {
            FieldValue::Keep => None,
            FieldValue::Clear => Some(None),
            FieldValue::Set(v) => Some(Some(v)),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for FieldValue<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(d)? {
            None => FieldValue::Clear,
            Some(v) => FieldValue::Set(v),
        })
    }
}

/// 多值字段：接受 `"A,B"` 或 `["A","B"]`。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct Multi(pub Vec<String>);

impl Multi {
    pub fn from_one(s: &str) -> Self {
        let parts: Vec<String> = s
            .split([',', ';', '/'])
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .map(|p| p.to_string())
            .collect();
        Multi(parts)
    }
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|s| s.trim().is_empty())
    }
}

impl<'de> Deserialize<'de> for Multi {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Multi;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("字符串或以字符串为元素的数组")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Multi, E> {
                Ok(Multi::from_one(v))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Multi, A::Error> {
                let mut out = Vec::new();
                while let Some(s) = seq.next_element::<String>()? {
                    out.push(s);
                }
                Ok(Multi(out))
            }
        }
        d.deserialize_any(V)
    }
}

/// 数字字段：接受 `3` 或 `"3/12"`（docs/api.md D14）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Numberish {
    pub number: Option<u32>,
    pub total: Option<u32>,
}

impl<'de> Deserialize<'de> for Numberish {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Numberish;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("整数、数字字符串或 \"1/10\"")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Numberish, E> {
                Ok(Numberish {
                    number: Some(v as u32),
                    total: None,
                })
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Numberish, E> {
                self.visit_u64(v.max(0) as u64)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Numberish, E> {
                let mut it = v.split('/');
                let number = it.next().and_then(|s| s.trim().parse().ok());
                let total = it.next().and_then(|s| s.trim().parse().ok());
                Ok(Numberish { number, total })
            }
        }
        d.deserialize_any(V)
    }
}

/// 写标签请求体中的补丁（docs/api.md §2.3）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagPatch {
    #[serde(default)]
    pub title: FieldValue<String>,
    #[serde(default)]
    pub artist: FieldValue<Multi>,
    #[serde(default)]
    pub albumartist: FieldValue<Multi>,
    #[serde(default)]
    pub album: FieldValue<String>,
    #[serde(default)]
    pub genre: FieldValue<Multi>,
    #[serde(default)]
    pub year: FieldValue<Numberish>,
    #[serde(default)]
    pub date: FieldValue<String>,
    #[serde(default)]
    pub track_number: FieldValue<Numberish>,
    #[serde(default)]
    pub track_total: FieldValue<Numberish>,
    #[serde(default)]
    pub disc_number: FieldValue<Numberish>,
    #[serde(default)]
    pub disc_total: FieldValue<Numberish>,
    #[serde(default)]
    pub comment: FieldValue<String>,
    #[serde(default)]
    pub lyrics: FieldValue<String>,
    #[serde(default)]
    pub release_type: FieldValue<String>,
    #[serde(default)]
    pub language: FieldValue<String>,
    /// 重命名模板（仅在请求 `rename: true` 时生效，见 §4）
    #[serde(default)]
    pub filename: FieldValue<String>,
}

/// 封面引用（docs/api.md §2.4）。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CoverSpec {
    Keep,
    Remove,
    Url { url: String },
    Upload { id: String },
}

impl Default for CoverSpec {
    fn default() -> Self {
        CoverSpec::Keep
    }
}

/// 读取出来的标签集合（docs/api.md §2.2）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct TagSet {
    pub title: Option<String>,
    pub artist: Vec<String>,
    pub albumartist: Vec<String>,
    pub album: Option<String>,
    pub genre: Vec<String>,
    pub year: Option<u32>,
    pub date: Option<String>,
    pub track_number: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_number: Option<u32>,
    pub disc_total: Option<u32>,
    pub comment: Option<String>,
    pub lyrics: Option<String>,
    pub release_type: Option<String>,
    pub language: Option<String>,
    pub language_detected: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AudioInfo {
    pub codec: Option<String>,
    pub container: String,
    pub lossless: bool,
    pub duration_ms: u64,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CoverInfo {
    pub thumb_url: String,
    pub full_url: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub format: String,
    pub etag: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Capabilities {
    pub writable: bool,
    pub can_write_lyrics: bool,
    pub can_write_cover: bool,
    pub reason: Option<String>,
}

impl Capabilities {
    pub fn writable(lyrics: bool, cover: bool) -> Self {
        Self {
            writable: true,
            can_write_lyrics: lyrics,
            can_write_cover: cover,
            reason: None,
        }
    }
}

/// `GET /tags` 的响应（docs/api.md §3.3）。
#[derive(Debug, Clone, Serialize)]
pub struct Tags {
    pub path: String,
    pub filename: String,
    pub size_bytes: u64,
    /// 文件修改时间，RFC3339 UTC；封面的 ETag 也基于它
    pub mtime: String,
    pub audio: AudioInfo,
    pub tags: TagSet,
    pub cover: Option<CoverInfo>,
    pub capabilities: Capabilities,
    /// 恒存在（无告警时为 `[]`）：客户端不必区分「没有」和「字段缺失」
    pub warnings: Vec<String>,
}

/// `PUT /tags` 请求（docs/api.md §3.4）。
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WriteRequest {
    pub patch: TagPatch,
    pub cover: CoverSpec,
    pub sidecar: Sidecar,
    pub rename: bool,
    pub dry_run: bool,
    /// FLAC 开头那段非标准 ID3v2 块：写入时把 Vorbis 缺的字段搬过去再剥掉（docs/api.md §7.4 规则 7）。
    /// 默认开 —— 不剥的话刚写完的 Vorbis 标签和旧 ID3 会互相矛盾。
    pub strip_id3: bool,
}

impl Default for WriteRequest {
    fn default() -> Self {
        Self {
            patch: TagPatch::default(),
            cover: CoverSpec::Keep,
            sidecar: Sidecar::default(),
            rename: false,
            dry_run: false,
            strip_id3: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sidecar {
    pub lrc: bool,
    pub cover: bool,
}

/// `PUT /tags` 响应（docs/api.md §3.4）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct WriteReport {
    pub path: String,
    pub renamed_to: Option<String>,
    pub written: Vec<String>,
    pub cleared: Vec<String>,
    pub unchanged: Vec<String>,
    pub sidecar_written: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

/// 目录条目（docs/api.md §2.1）。
#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub kind: &'static str,
    pub size_bytes: Option<u64>,
    pub mtime: String,
    pub ext: Option<String>,
    pub supported: bool,
    pub has_sidecar_lrc: bool,
    pub child_count: Option<usize>,
    pub record: Option<Record>,
}

/// 作业进度（docs/api.md §2.6）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JobProgress {
    pub total: usize,
    pub done: usize,
    pub ok: usize,
    pub failed: usize,
    pub skipped: usize,
}

/// 作业（docs/api.md §2.6）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub request: serde_json::Value,
    pub progress: JobProgress,
    pub error: Option<ErrorBody>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

/// 作业明细（docs/api.md §2.6 `JobItem`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobItem {
    pub path: String,
    pub state: String,
    pub source: Option<String>,
    pub score: Option<i32>,
    pub matched: Option<serde_json::Value>,
    pub renamed_to: Option<String>,
    pub message: Option<String>,
}

/// 处理记录（docs/api.md §2.7）。
#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub path: String,
    pub state: String,
    pub source: Option<String>,
    pub message: Option<String>,
    pub updated_at: String,
    /// 记录指向的文件已不存在（GET /records 时计算）
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}
