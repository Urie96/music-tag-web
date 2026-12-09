//! 单文件自动刮削（`docs/api.md` §3.12 的核心步骤）。
//!
//! 流程：读当前标签 → 按音源顺序逐个搜索 → 命中即停 → 写标签（+歌词 +封面）。
//! 作业/进度/取消由 API 层负责，这里只做"一个文件"的可测试单元。

use std::path::Path;

use crate::error::Result;
use crate::model::{CoverSpec, FieldValue, Multi, Sidecar, TagPatch, WriteRequest};
use crate::score::{accept, score, MatchMode};
use crate::source::{self, Candidate, Query, Source};
use crate::tags::{cover as cover_mod, CoverAction};

/// 作业级配置（对应 `POST /autotag/jobs` 的请求体）。
#[derive(Debug, Clone)]
pub struct AutotagConfig {
    pub sources: Vec<Source>,
    pub mode: MatchMode,
    /// 只填空字段，不覆盖已有标签
    pub only_empty: bool,
    pub lyrics: bool,
    pub cover: bool,
    pub lrc_file: bool,
    pub cover_file: bool,
    pub rename: bool,
    pub rename_template: Option<String>,
}

impl Default for AutotagConfig {
    fn default() -> Self {
        Self {
            sources: Source::ALL.to_vec(),
            mode: MatchMode::Strict,
            only_empty: false,
            lyrics: true,
            cover: true,
            lrc_file: false,
            cover_file: false,
            rename: false,
            rename_template: None,
        }
    }
}

/// 单文件结果（映射到 `JobItem` 与 `record`）。
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub state: &'static str, // ok | skipped | failed
    pub source: Option<String>,
    pub score: Option<i32>,
    pub matched: Option<serde_json::Value>,
    pub renamed_to: Option<String>,
    pub message: Option<String>,
}

impl Outcome {
    pub fn skipped(msg: impl Into<String>) -> Self {
        Self {
            state: "skipped",
            message: Some(msg.into()),
            ..Default::default()
        }
    }
    pub fn failed(msg: impl Into<String>) -> Self {
        Self {
            state: "failed",
            message: Some(msg.into()),
            ..Default::default()
        }
    }
}

/// 对一个文件执行刮削。`rel` 是相对曲库根的路径（用于记录与回显）。
pub async fn run_file(abs: &Path, rel: &str, cfg: &AutotagConfig) -> Outcome {
    let tags = match crate::tags::read(abs) {
        Ok(t) => t,
        Err(e) => return Outcome::failed(format!("读取标签失败: {e}")),
    };

    let title = tags
        .tags
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            abs.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
    let query = Query {
        title,
        artist: tags.tags.artist.first().cloned(),
        album: tags.tags.album.clone(),
        duration_ms: None,
    };

    let mut source_error: Option<String> = None;
    for &src in &cfg.sources {
        let (items, reports) = source::lookup(&[src], &query, 10).await;
        if let Some(err) = reports.iter().find(|r| !r.ok).and_then(|r| r.error.clone()) {
            source_error = Some(format!("{}: {err}", src.id()));
            continue;
        }
        let Some((cand, score)) = pick(&items, &query, cfg.mode) else {
            continue;
        };
        return apply(abs, rel, &tags, &cand, score, cfg).await;
    }

    match source_error {
        Some(e) => Outcome::failed(format!("所有音源均未命中（{e}）")),
        None => Outcome::skipped("未找到匹配的元数据"),
    }
}

/// 在候选里挑第一个满足阈值的（标题分数 + 总分，见 §5.3）。
fn pick(items: &[Candidate], query: &Query, mode: MatchMode) -> Option<(Candidate, i32)> {
    for c in items {
        let title_score = score(&query.title, &c.title);
        let total = crate::score::total_score(
            &query.title,
            query.artist.as_deref(),
            query.album.as_deref(),
            &c.title,
            &c.artist,
            Some(c.album.as_str()),
        );
        if accept(mode, title_score, total) {
            return Some((c.clone(), total));
        }
    }
    None
}

async fn apply(
    abs: &Path,
    rel: &str,
    tags: &crate::model::Tags,
    cand: &Candidate,
    score: i32,
    cfg: &AutotagConfig,
) -> Outcome {
    let only = cfg.only_empty;
    let mut patch = TagPatch::default();

    if !only || tags.tags.title.as_deref().unwrap_or("").trim().is_empty() {
        patch.title = FieldValue::Set(cand.title.clone());
    }
    if !only || tags.tags.artist.is_empty() {
        patch.artist = FieldValue::Set(Multi(cand.artist.clone()));
    }
    if !only || tags.tags.album.as_deref().unwrap_or("").trim().is_empty() {
        patch.album = FieldValue::Set(cand.album.clone());
    }
    if !only || tags.tags.albumartist.is_empty() {
        let aa = if cand.albumartist.is_empty() {
            cand.artist.clone()
        } else {
            cand.albumartist.clone()
        };
        if !aa.is_empty() {
            patch.albumartist = FieldValue::Set(Multi(aa));
        }
    }
    if let Some(y) = cand.year {
        if !only || tags.tags.year.is_none() {
            patch.year = FieldValue::Set(crate::model::Numberish {
                number: Some(y),
                total: None,
            });
        }
    }
    if let Some(r) = cfg.rename_template.as_ref() {
        if cfg.rename {
            patch.filename = FieldValue::Set(r.clone());
        }
    }

    // 歌词
    let mut warnings: Vec<String> = Vec::new();
    if cfg.lyrics {
        let src = Source::parse(cand.source).unwrap_or(Source::Netease);
        match source::lyric(src, &cand.lyric_id).await {
            Ok(l) => {
                if !only || tags.tags.lyrics.is_none() {
                    patch.lyrics = FieldValue::Set(l.lyrics);
                }
            }
            Err(e) => warnings.push(format!("歌词获取失败: {e}")),
        }
    }

    // 封面
    let mut cover_action = CoverAction::Keep;
    if cfg.cover {
        if let Some(url) = cand.cover_url.as_deref() {
            match cover_mod::download(url).await {
                Ok(bytes) => match cover_mod::normalize(&bytes, 2048) {
                    Ok(bytes) => cover_action = CoverAction::Set { bytes, mime: None },
                    Err(e) => warnings.push(format!("封面处理失败: {e}")),
                },
                Err(e) => warnings.push(format!("封面下载失败: {e}")),
            }
        }
    }

    let req = WriteRequest {
        patch,
        cover: CoverSpec::Keep,
        sidecar: Sidecar {
            lrc: cfg.lrc_file,
            cover: cfg.cover_file,
        },
        rename: cfg.rename,
        dry_run: false,
        strip_id3: true,
    };

    match crate::tags::write(abs, &req, &cover_action) {
        Ok(report) => {
            let mut msg = warnings.join("; ");
            if msg.is_empty() {
                msg = String::new();
            }
            let _ = rel;
            Outcome {
                state: "ok",
                source: Some(cand.source.to_string()),
                score: Some(score),
                matched: Some(serde_json::json!({
                    "title": cand.title,
                    "artist": cand.artist,
                    "album": cand.album,
                })),
                renamed_to: report.renamed_to,
                message: if msg.is_empty() { None } else { Some(msg) },
            }
        }
        Err(e) => Outcome::failed(format!("写入失败: {e}")),
    }
}

/// 列出一个目录下的候选音频文件（供作业展开）。
pub fn expand(library: &crate::Library, rel: &str, recursive: bool) -> Result<Vec<String>> {
    let abs = library.resolve_existing(rel)?;
    let mut out = Vec::new();
    if abs.is_file() {
        if crate::tags::is_supported(&abs) {
            out.push(library.relative(&abs));
        }
        return Ok(out);
    }
    let mut stack = vec![abs];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                if recursive {
                    stack.push(path);
                }
                continue;
            }
            if crate::tags::is_supported(&path) {
                out.push(library.relative(&path));
            }
        }
    }
    out.sort();
    Ok(out)
}
