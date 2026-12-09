//! HTTP 层。契约见 `docs/api.md`；未实现的接口返回 501 并带上文档里的错误码。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Multipart, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use tokio::io::{AsyncSeekExt, AsyncReadExt};
use serde::{Deserialize, Serialize};
use serde_json::json;

mod jobs;

use mtw_core::error::{CoreError, ErrorBody};
use mtw_core::fs::FileIdentity;
use mtw_core::model::{CoverSpec, Job, JobProgress, WriteReport, WriteRequest};
use mtw_core::{fs, Library, Store};

struct AppState {
    lib: Arc<Library>,
    data_dir: PathBuf,
    cover_thumb_size: u32,
    store: Arc<Store>,
    hub: Arc<jobs::JobHub>,
}

type Shared = Arc<AppState>;

fn router(state: Shared) -> Router {
    Router::new()
        .route("/api/v1/meta", get(meta))
        .route("/api/v1/fs/list", get(list))
        .route("/api/v1/fs/delete", post(delete_files))
        .route("/api/v1/tags", get(get_tags).put(put_tags))
        .route("/api/v1/cover", get(get_cover))
        .route("/api/v1/stream", get(stream_audio))
        .route("/api/v1/covers", post(post_cover))
        .route("/api/v1/covers/{id}", get(get_uploaded_cover).delete(delete_cover))
        // 尚未实现（保持契约可见）
        .route("/api/v1/tags/batch", put(put_tags_batch))
        .route("/api/v1/lookup", post(lookup))
        .route("/api/v1/lookup/fingerprint", post(fingerprint))
        .route("/api/v1/lyric", get(lyric))
        .route("/api/v1/autotag/jobs", post(post_autotag_job))
        .route("/api/v1/jobs", get(list_jobs))
        .route("/api/v1/jobs/{id}", get(get_job))
        .route("/api/v1/jobs/{id}/events", get(job_events))
        .route("/api/v1/jobs/{id}/cancel", post(cancel_job))
        .route("/api/v1/records", get(records))
        .route("/api/v1/records/reconcile", post(reconcile_records))
        .route("/api/v1/tidy", post(tidy))
        .with_state(state)
}

// ---------------- 错误 ----------------

fn fail(e: CoreError, path: Option<String>) -> Response {
    let (status, _) = e.code();
    let body = ErrorBody::of(&e, path);
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(body),
    )
        .into_response()
}

// ---------------- GET /meta ----------------

#[derive(Serialize)]
struct SourceMeta {
    id: &'static str,
    name: &'static str,
    can_lookup: bool,
    can_lyric: bool,
}

async fn meta(State(st): State<Shared>) -> Json<serde_json::Value> {
    let mut sources: Vec<SourceMeta> = mtw_core::source::Source::ALL
        .iter()
        .map(|s| SourceMeta {
            id: s.id(),
            name: s.display(),
            can_lookup: s.can_lookup(),
            can_lyric: s.can_lyric(),
        })
        .collect();
    // 聚合源
    sources.push(SourceMeta {
        id: "smart",
        name: "智能刮削",
        can_lookup: true,
        can_lyric: false,
    });
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "root_label": st.lib.label(),
        "allow_ext": mtw_core::ALLOW_EXT,
        "cover_thumb_size": st.cover_thumb_size,
        "sources": sources,
        "limits": {
            "sync_batch_max": 100,
            "max_page_size": 1000,
            "upload_max_bytes": 20 * 1024 * 1024,
            "lookup_limit_per_source": 20,
        },
        "features": { "fingerprint": mtw_core::source::acoustid::available() },
    }))
}

// ---------------- GET /fs/list ----------------

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default = "root_path")]
    path: String,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    order: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    include_unsupported: bool,
    /// 递归平铺子目录里的文件（目录本身不返回）
    #[serde(default)]
    recursive: bool,
    #[serde(default)]
    with_record: Option<bool>,
}

fn root_path() -> String {
    "/".to_string()
}

async fn list(State(st): State<Shared>, Query(q): Query<ListQuery>) -> Response {
    let sort = match q.sort.as_deref() {
        Some("mtime") => fs::SortBy::Mtime,
        Some("size") => fs::SortBy::Size,
        _ => fs::SortBy::Name,
    };
    let order = match q.order.as_deref() {
        Some("desc") => fs::Order::Desc,
        _ => fs::Order::Asc,
    };
    let opts = fs::ListOptions {
        sort,
        order,
        query: q.q.as_deref(),
        include_unsupported: q.include_unsupported,
        recursive: q.recursive,
        limit: 5000,
    };
    match fs::list(&st.lib, &q.path, &opts) {
        Ok(mut out) => {
            // 附上每个文件最近一次处理记录（角标）
            if q.with_record.unwrap_or(true) {
                // 平铺时文件散在各个子目录里，按「本层」查不到，得按具体路径批量取
                let mut records = if q.recursive {
                    let paths: Vec<String> = out.ids.keys().cloned().collect();
                    st.store.records_for(&paths).unwrap_or_default()
                } else {
                    st.store.records_in_dir(&out.path).unwrap_or_default()
                };
                // 文件被 `mv` 走了：没记录的条目按「身份」去认领旧记录（D33）。
                // 这是 GET 里唯一的写操作，幂等且不丢信息（只改主键），见 API 文档 D5 例外。
                let orphans: std::collections::HashMap<_, _> = out
                    .ids
                    .iter()
                    .filter(|(p, _)| !records.contains_key(*p))
                    .map(|(p, id)| (p.clone(), *id))
                    .collect();
                if !orphans.is_empty() {
                    let adopted = st.store.adopt_records(
                        &orphans,
                        |old| st.lib.resolve(old).map(|p| !p.exists()).unwrap_or(true),
                        false,
                    );
                    if let Ok(adopted) = adopted {
                        for (_, new_path, rec) in adopted {
                            records.insert(new_path, rec);
                        }
                    }
                }
                for entry in out.entries.iter_mut() {
                    if entry.kind == "file" {
                        entry.record = records.get(&entry.path).cloned();
                    }
                }
            }
            Json(json!({
            "path": out.path,
            "parent": out.parent,
            "entries": out.entries,
            "summary": {"dirs": out.dirs, "files": out.files, "bytes": out.bytes},
            "truncated": out.truncated,
        }))
            .into_response()
        }
        Err(e) => fail(e, Some(q.path)),
    }
}

#[derive(Deserialize)]
struct DeleteBody {
    paths: Vec<String>,
    #[serde(default)]
    dry_run: bool,
}

/// `POST /fs/delete`（§3.21）：从曲库里删文件。只删文件、不删目录、不进回收站。
async fn delete_files(State(st): State<Shared>, Json(body): Json<DeleteBody>) -> Response {
    if body.paths.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"code": "BAD_REQUEST", "message": "paths 不能为空"}})),
        )
            .into_response();
    }
    let outcomes = fs::delete_many(&st.lib, &body.paths, body.dry_run);
    // 删成功的顺手清掉 record（dry_run 不动）
    if !body.dry_run {
        for o in outcomes.iter().filter(|o| o.ok) {
            let _ = st.store.delete_record(&o.path);
        }
    }
    Json(json!({
        "items": outcomes
            .iter()
            .map(|o| json!({"path": o.path, "ok": o.ok, "error": o.error}))
            .collect::<Vec<_>>(),
        "dry_run": body.dry_run,
    }))
    .into_response()
}

// ---------------- GET/PUT /tags ----------------

#[derive(Deserialize)]
struct TagsQuery {
    path: String,
}

async fn get_tags(State(st): State<Shared>, Query(q): Query<TagsQuery>) -> Response {
    let abs = match st.lib.resolve_existing(&q.path) {
        Ok(p) => p,
        Err(e) => return fail(e, Some(q.path)),
    };
    match mtw_core::tags::read(&abs) {
        Ok(mut tags) => {
            tags.path = st.lib.relative(&abs);
            if let Some(cover) = tags.cover.as_mut() {
                let enc = urlencode(&tags.path);
                cover.thumb_url = format!("/api/v1/cover?path={enc}&size=thumb");
                cover.full_url = format!("/api/v1/cover?path={enc}&size=full");
            }
            Json(tags).into_response()
        }
        Err(e) => fail(e, Some(q.path)),
    }
}

#[derive(Deserialize)]
struct PutTagsBody {
    path: String,
    #[serde(default)]
    patch: mtw_core::model::TagPatch,
    #[serde(default)]
    cover: CoverSpec,
    #[serde(default)]
    rename: bool,
    #[serde(default)]
    dry_run: bool,
    /// FLAC 开头的非标准 ID3v2 块是否在写入时剥离（默认开，见 docs/api.md §7.4 规则 7）
    #[serde(default = "default_true")]
    strip_id3: bool,
}

async fn put_tags(
    State(st): State<Shared>,
    Json(body): Json<PutTagsBody>,
) -> Response {
    let abs = match st.lib.resolve_existing(&body.path) {
        Ok(p) => p,
        Err(e) => return fail(e, Some(body.path)),
    };
    let action = match mtw_core::tags::cover::resolve(&body.cover, Some(&st.data_dir.join("covers"))).await {
        Ok(a) => a,
        Err(e) => return fail(e, Some(body.path)),
    };
    let req = WriteRequest {
        patch: body.patch,
        cover: body.cover,
        rename: body.rename,
        dry_run: body.dry_run,
        strip_id3: body.strip_id3,
    };
    match mtw_core::tags::write(&abs, &req, &action) {
        Ok(mut report) => {
            report.path = st.lib.relative(&abs);
            // 模板改名后记录要跟着文件走，否则新路径上没角标、旧路径留一条 missing
            let renamed = report
                .renamed_to
                .clone()
                .map(|p| st.lib.relative(PathBuf::from(p).as_path()));
            // 预览（dry_run）什么都没落盘，记录也不能动：否则点一下「预览」就变成
            // 已刮削，甚至把记录搬到「将会改成」的那个还不存在的路径上。
            if !req.dry_run {
                let record_path = renamed.clone().unwrap_or_else(|| report.path.clone());
                // 先把旧行搬到新路径（否则 rename 会用旧内容覆盖刚写的状态），再写本次结果
                if record_path != report.path {
                    let _ = st.store.rename_record(&report.path, &record_path);
                }
                let final_abs = renamed.as_deref().map(Path::new).unwrap_or(abs.as_path());
                let _ = st.store.upsert_record(
                    &record_path,
                    "ok",
                    None,
                    None,
                    FileIdentity::stat(final_abs),
                );
            }
            report.renamed_to = renamed;
            Json::<WriteReport>(report).into_response()
        }
        Err(e) => fail(e, Some(body.path)),
    }
}

fn safe_id(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect()
}

// ---------------- POST /lookup ----------------

#[derive(Deserialize)]
struct LookupBody {
    query: mtw_core::source::Query,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default = "default_mode")]
    mode: String,
    #[serde(default = "default_limit")]
    limit_per_source: usize,
    #[serde(default)]
    include_lyric: bool,
}

fn default_mode() -> String {
    "single".to_string()
}
fn default_limit() -> usize {
    10
}

async fn lookup(Json(body): Json<LookupBody>) -> Response {
    use mtw_core::source::Source;

    if body.query.title.trim().is_empty() {
        return fail(CoreError::PathInvalid, None).into_response();
    }

    // 音源解析：smart 展开为全部可用源
    let mut ids = body.sources.clone();
    let mut is_smart = body.mode == "smart";
    if ids.is_empty() {
        ids = Source::ALL.iter().map(|s| s.id().to_string()).collect();
    }
    if ids.iter().any(|s| s == "smart") {
        is_smart = true;
        ids = Source::ALL.iter().map(|s| s.id().to_string()).collect();
    }
    let mut unknown = Vec::new();
    let sources: Vec<Source> = ids
        .iter()
        .filter_map(|s| match Source::parse(s) {
            Some(src) => Some(src),
            None => {
                unknown.push(s.clone());
                None
            }
        })
        .collect();
    if sources.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"code": "BAD_REQUEST",
                "message": format!("无可用音源: {:?}", unknown)}})),
        )
            .into_response();
    }

    let limit = body.limit_per_source.clamp(1, 30);
    let (mut results, reports) = if is_smart {
        mtw_core::source::smart(&sources, &body.query, limit).await
    } else {
        let (items, reports) = mtw_core::source::lookup(&sources, &body.query, limit).await;
        (items, reports)
    };

    if results.is_empty() && reports.iter().all(|r| !r.ok) {
        return fail(CoreError::AllSourcesFailed, None);
    }
    if body.include_lyric {
        for c in results.iter_mut() {
            c.has_lyric = c.has_lyric && !c.lyric_id.is_empty();
        }
    }

    Json(json!({
        "results": results,
        "sources": reports,
        "unknown_sources": unknown,
    }))
    .into_response()
}

// ---------------- GET /lyric ----------------

#[derive(Deserialize)]
struct LyricQuery {
    source: String,
    id: String,
}

async fn lyric(Query(q): Query<LyricQuery>) -> Response {
    use mtw_core::source::Source;
    let Some(src) = Source::parse(&q.source) else {
        return fail(CoreError::LyricUnsupported, None);
    };
    match mtw_core::source::lyric(src, &q.id).await {
        Ok(l) => Json(l).into_response(),
        Err(e) => fail(e, None),
    }
}


// ---------------- 作业 / 记录 ----------------

#[derive(Deserialize)]
struct AutotagBody {
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    recursive: bool,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    only_empty: bool,
    #[serde(default)]
    write: WriteFlags,
    #[serde(default)]
    rename: bool,
    #[serde(default)]
    rename_template: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WriteFlags {
    lyrics: Option<bool>,
    cover: Option<bool>,
}

async fn post_autotag_job(
    State(st): State<Shared>,
    Json(body): Json<AutotagBody>,
) -> Response {
    use mtw_core::score::MatchMode;
    use mtw_core::source::Source;

    if body.paths.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"code": "BAD_REQUEST", "message": "paths 不能为空"}})),
        )
            .into_response();
    }

    // 展开成文件清单（目录 → 音频文件）
    let mut files: Vec<String> = Vec::new();
    for p in &body.paths {
        match mtw_core::autotag::expand(&st.lib, p, body.recursive) {
            Ok(mut v) => files.append(&mut v),
            Err(e) => return fail(e, Some(p.clone())),
        }
    }
    files.sort();
    files.dedup();
    if files.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"code": "BAD_REQUEST", "message": "没有可处理的音频文件"}})),
        )
            .into_response();
    }

    // 音源
    let mut sources: Vec<Source> = if body.sources.is_empty() {
        Source::TEXT.to_vec()
    } else {
        body.sources
            .iter()
            .filter(|s| **s != "smart")
            .filter_map(|s| Source::parse(s))
            .collect()
    };
    if sources.is_empty() {
        sources = Source::TEXT.to_vec();
    }

    let cfg = mtw_core::autotag::AutotagConfig {
        sources,
        mode: if body.mode.as_deref() == Some("loose") {
            MatchMode::Loose
        } else {
            MatchMode::Strict
        },
        only_empty: body.only_empty,
        lyrics: body.write.lyrics.unwrap_or(true),
        cover: body.write.cover.unwrap_or(true),
        rename: body.rename,
        rename_template: body.rename_template.clone(),
    };

    let id = format!(
        "j_{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let job = Job {
        id: id.clone(),
        kind: "autotag".into(),
        state: "queued".into(),
        request: json!({
            "paths": body.paths,
            "recursive": body.recursive,
            "sources": body.sources,
            "mode": body.mode,
            "only_empty": body.only_empty,
            "rename": body.rename,
        }),
        progress: JobProgress {
            total: files.len(),
            ..Default::default()
        },
        error: None,
        created_at: mtw_core::now_rfc3339(),
        started_at: None,
        finished_at: None,
    };
    if let Err(e) = st.store.job_create(&job) {
        return fail(e, None);
    }
    if let Err(e) = st.store.job_items_init(&id, &files) {
        return fail(e, None);
    }

    jobs::spawn_autotag(
        st.hub.clone(),
        st.store.clone(),
        st.lib.clone(),
        id.clone(),
        files,
        cfg,
    );

    (StatusCode::ACCEPTED, Json(json!({ "job": job }))).into_response()
}

#[derive(Deserialize)]
struct PageQuery {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    page: Option<u32>,
    #[serde(default)]
    page_size: Option<u32>,
    #[serde(default)]
    items_page: Option<u32>,
    #[serde(default)]
    items_page_size: Option<u32>,
    #[serde(default)]
    items_state: Option<String>,
}

fn page_of(q: &PageQuery) -> (u32, u32) {
    (
        q.page.unwrap_or(1).max(1),
        q.page_size.unwrap_or(50).clamp(1, 1000),
    )
}

async fn list_jobs(State(st): State<Shared>, Query(q): Query<PageQuery>) -> Response {
    let (page, size) = page_of(&q);
    match st
        .store
        .jobs_page(q.kind.as_deref(), q.state.as_deref(), page, size)
    {
        Ok((total, items)) => Json(json!({
            "page": page, "page_size": size, "total": total, "items": items
        }))
        .into_response(),
        Err(e) => fail(e, None),
    }
}

async fn get_job(
    State(st): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(q): Query<PageQuery>,
) -> Response {
    let job = match st.store.job_get(&id) {
        Ok(Some(j)) => j,
        Ok(None) => return fail(CoreError::JobNotFound, None),
        Err(e) => return fail(e, None),
    };
    let ip = q.items_page.unwrap_or(1).max(1);
    let ips = q.items_page_size.unwrap_or(50).clamp(1, 1000);
    match st
        .store
        .job_items_page(&id, q.items_state.as_deref(), ip, ips)
    {
        Ok((total, items)) => Json(json!({
            "id": job.id, "kind": job.kind, "state": job.state,
            "request": job.request, "progress": job.progress, "error": job.error,
            "created_at": job.created_at, "started_at": job.started_at, "finished_at": job.finished_at,
            "items": { "page": ip, "page_size": ips, "total": total, "items": items }
        }))
        .into_response(),
        Err(e) => fail(e, None),
    }
}

async fn cancel_job(
    State(st): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let job = match st.store.job_get(&id) {
        Ok(Some(j)) => j,
        Ok(None) => return fail(CoreError::JobNotFound, None),
        Err(e) => return fail(e, None),
    };
    if jobs::is_finished(&job) {
        return fail(CoreError::JobFinished, None);
    }
    st.hub.cancel(&id);
    (StatusCode::ACCEPTED, Json(json!({"id": id, "state": "canceling"}))).into_response()
}

async fn job_events(
    State(st): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use futures::StreamExt;

    let job = match st.store.job_get(&id) {
        Ok(Some(j)) => j,
        Ok(None) => return fail(CoreError::JobNotFound, None),
        Err(e) => return fail(e, None),
    };

    // 已结束：直接给快照 + done
    if jobs::is_finished(&job) {
        let stream = futures::stream::iter(vec![
            Ok::<_, std::convert::Infallible>(
                Event::default().event("progress").data(
                    serde_json::to_string(&job.progress).unwrap_or_default(),
                ),
            ),
            Ok(Event::default().event("done").data(
                json!({"state": job.state, "finished_at": job.finished_at}).to_string(),
            )),
        ]);
        return Sse::new(stream).into_response();
    }

    let Some(rx) = st.hub.subscribe(&id) else {
        // 进程重启后历史作业没有通道：给一个快照后关闭
        let snapshot = json!({"state": job.state, "progress": job.progress, "reconnected": true});
        let stream = futures::stream::iter(vec![Ok::<_, std::convert::Infallible>(
            Event::default().event("done").data(snapshot.to_string()),
        )]);
        return Sse::new(stream).into_response();
    };

    // 首帧补一个当前进度快照
    let snapshot = Event::default()
        .event("progress")
        .data(serde_json::to_string(&job.progress).unwrap_or_default());

    let live = futures::stream::unfold((rx, false), |(mut rx, finished)| async move {
        if finished {
            return None;
        }
        match rx.recv().await {
            Ok(ev) => {
                let is_done = ev.event == "done";
                Some((
                    Ok::<_, std::convert::Infallible>(Event::default().event(ev.event).data(ev.data)),
                    (rx, is_done),
                ))
            }
            Err(_) => None,
        }
    });

    let stream = futures::stream::once(async move { Ok::<_, std::convert::Infallible>(snapshot) })
        .chain(live);

    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

#[derive(Deserialize)]
struct ReconcileBody {
    /// 要扫的目录/文件，默认整个曲库根
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default = "default_true")]
    recursive: bool,
    #[serde(default = "default_true")]
    dry_run: bool,
}

/// `POST /records/reconcile`（§3.20）：文件被 `mv` 走以后，靠身份把「旧路径已消失」
/// 的记录认领回新路径（D33）。`fs/list` 只在当前目录做同样的事，这个是全库兜底。
async fn reconcile_records(State(st): State<Shared>, Json(body): Json<ReconcileBody>) -> Response {
    let paths = if body.paths.is_empty() {
        vec!["/".to_string()]
    } else {
        body.paths.clone()
    };
    let mut files: Vec<String> = Vec::new();
    for p in &paths {
        match mtw_core::autotag::expand(&st.lib, p, body.recursive) {
            Ok(mut v) => files.append(&mut v),
            Err(e) => return fail(e, Some(p.clone())),
        }
    }
    files.sort();
    files.dedup();
    let scanned = files.len();

    // 已经有记录的路径不动：否则会把刚写的新记录盖成旧的
    let known = match st.store.record_paths(&files) {
        Ok(k) => k,
        Err(e) => return fail(e, None),
    };
    let mut ids: std::collections::HashMap<String, FileIdentity> =
        std::collections::HashMap::new();
    for rel in files.iter().filter(|p| !known.contains(*p)) {
        let Ok(abs) = st.lib.resolve(rel) else { continue };
        if let Some(id) = FileIdentity::stat(&abs) {
            ids.insert(rel.clone(), id);
        }
    }
    let candidates = ids.len();
    let adopted = match st.store.adopt_records(
        &ids,
        |old| st.lib.resolve(old).map(|p| !p.exists()).unwrap_or(true),
        body.dry_run,
    ) {
        Ok(v) => v,
        Err(e) => return fail(e, None),
    };
    Json(json!({
        "scanned": scanned,
        "candidates": candidates,
        "adopted": adopted
            .iter()
            .map(|(from, to, _)| json!({"from": from, "to": to}))
            .collect::<Vec<_>>(),
        "dry_run": body.dry_run,
    }))
    .into_response()
}

async fn records(State(st): State<Shared>, Query(q): Query<PageQuery>) -> Response {
    let (page, size) = page_of(&q);
    let prefix = q.prefix.unwrap_or_else(|| "/".to_string());
    match st
        .store
        .records_page(&prefix, q.state.as_deref(), page, size)
    {
        Ok((total, mut items)) => {
            for r in items.iter_mut() {
                r.missing = match st.lib.resolve(&r.path) {
                    Ok(p) => !p.exists(),
                    Err(_) => true,
                };
            }
            Json(json!({
            "page": page, "page_size": size, "total": total, "items": items
        }))
            .into_response()
        }
        Err(e) => fail(e, None),
    }
}


// ---------------- PUT /tags/batch ----------------

#[derive(Deserialize)]
struct BatchBody {
    #[serde(default)]
    paths: Vec<String>,
    /// 原始 JSON，保留「缺省=不改 / null=清空」的区别，worker 里再反序列化
    #[serde(default)]
    patch: serde_json::Value,
    #[serde(default)]
    cover: serde_json::Value,
    #[serde(default)]
    rename: bool,
    #[serde(default)]
    dry_run: bool,
    #[serde(default = "default_true")]
    strip_id3: bool,
    #[serde(default)]
    recursive: bool,
}

#[derive(Deserialize)]
struct AsyncQuery {
    #[serde(default)]
    r#async: Option<String>,
}

async fn put_tags_batch(
    State(st): State<Shared>,
    Query(q): Query<AsyncQuery>,
    Json(body): Json<BatchBody>,
) -> Response {
    use mtw_core::model::{CoverSpec, TagPatch};

    if body.paths.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"code": "BAD_REQUEST", "message": "paths 不能为空"}})),
        )
            .into_response();
    }
    // 先校验 patch/cover 结构
    let patch: TagPatch = match serde_json::from_value(body.patch.clone()) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": {"code": "BAD_REQUEST",
                    "message": format!("patch 结构非法: {e}")}})),
            )
                .into_response()
        }
    };
    let cover: CoverSpec = if body.cover.is_null() {
        CoverSpec::Keep
    } else {
        match serde_json::from_value(body.cover.clone()) {
            Ok(c) => c,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": {"code": "BAD_REQUEST",
                        "message": format!("cover 结构非法: {e}")}})),
                )
                    .into_response()
            }
        }
    };

    // 展开文件
    let mut files: Vec<String> = Vec::new();
    for p in &body.paths {
        match mtw_core::autotag::expand(&st.lib, p, body.recursive) {
            Ok(mut v) => files.append(&mut v),
            Err(e) => return fail(e, Some(p.clone())),
        }
    }
    files.sort();
    files.dedup();
    if files.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"code": "BAD_REQUEST", "message": "没有可处理的音频文件"}})),
        )
            .into_response();
    }

    let mode = q.r#async.as_deref().unwrap_or("auto");
    let sync_max = 100usize;
    let run_async = match mode {
        "always" => true,
        "never" => {
            if files.len() > sync_max {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": {"code": "BATCH_TOO_LARGE",
                        "message": format!("同步模式上限 {sync_max} 个文件，实际 {}", files.len())}})),
                )
                    .into_response();
            }
            false
        }
        _ => files.len() > sync_max,
    };

    if !run_async {
        let action = match mtw_core::tags::cover::resolve(&cover, Some(&st.data_dir.join("covers"))).await {
            Ok(a) => a,
            Err(e) => return fail(e, None),
        };
        let mut results = Vec::new();
        let (mut ok, mut failed) = (0usize, 0usize);
        for rel in &files {
            let abs = match st.lib.resolve_existing(rel) {
                Ok(p) => p,
                Err(e) => {
                    failed += 1;
                    results.push(json!({"path": rel, "ok": false,
                        "error": {"code": e.code().1, "message": e.to_string()}}));
                    continue;
                }
            };
            let req = WriteRequest {
                patch: patch.clone(),
                cover: cover.clone(),
                rename: body.rename,
                dry_run: body.dry_run,
                strip_id3: body.strip_id3,
            };
            match mtw_core::tags::write(&abs, &req, &action) {
                Ok(r) => {
                    ok += 1;
                    if !body.dry_run {
                        let record_path = r
                            .renamed_to
                            .as_deref()
                            .map(|p| st.lib.relative(Path::new(p)))
                            .unwrap_or_else(|| rel.clone());
                        if record_path != *rel {
                            let _ = st.store.rename_record(rel, &record_path);
                        }
                        let final_abs =
                            r.renamed_to.as_deref().map(Path::new).unwrap_or(abs.as_path());
                        let _ = st.store.upsert_record(
                            &record_path,
                            "ok",
                            None,
                            None,
                            FileIdentity::stat(final_abs),
                        );
                    }
                    results.push(json!({
                        "path": rel, "ok": true, "renamed_to": r.renamed_to,
                        "warnings": r.warnings
                    }));
                }
                Err(e) => {
                    failed += 1;
                    results.push(json!({"path": rel, "ok": false,
                        "error": {"code": e.code().1, "message": e.to_string()}}));
                }
            }
        }
        return Json(json!({"ok": ok, "failed": failed, "results": results, "dry_run": body.dry_run}))
            .into_response();
    }

    // 异步：建作业
    let id = format!(
        "j_{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let job = Job {
        id: id.clone(),
        kind: "batch_tags".into(),
        state: "queued".into(),
        request: json!({
            "paths": body.paths,
            "patch": body.patch,
            "cover": body.cover,
            "rename": body.rename,
            "dry_run": body.dry_run,
        }),
        progress: JobProgress {
            total: files.len(),
            ..Default::default()
        },
        error: None,
        created_at: mtw_core::now_rfc3339(),
        started_at: None,
        finished_at: None,
    };
    if let Err(e) = st.store.job_create(&job) {
        return fail(e, None);
    }
    if let Err(e) = st.store.job_items_init(&id, &files) {
        return fail(e, None);
    }
    jobs::spawn_batch(
        st.hub.clone(),
        st.store.clone(),
        st.lib.clone(),
        id.clone(),
        files,
        jobs::BatchSpec {
            patch,
            cover,
            rename: body.rename,
            dry_run: body.dry_run,
            strip_id3: body.strip_id3,
        },
        st.data_dir.join("covers"),
    );
    (StatusCode::ACCEPTED, Json(json!({"job": job}))).into_response()
}

// ---------------- POST /lookup/fingerprint ----------------

#[derive(Deserialize)]
struct FingerprintBody {
    path: String,
}

async fn fingerprint(State(st): State<Shared>, Json(body): Json<FingerprintBody>) -> Response {
    if !mtw_core::source::acoustid::available() {
        return fail(CoreError::FingerprintUnavailable, Some(body.path));
    }
    let abs = match st.lib.resolve_existing(&body.path) {
        Ok(p) => p,
        Err(e) => return fail(e, Some(body.path)),
    };
    match mtw_core::source::acoustid::lookup(&abs).await {
        Ok((duration_ms, results)) => Json(json!({
            "duration_ms": duration_ms,
            "path": st.lib.relative(&abs),
            "results": results,
        }))
        .into_response(),
        Err(e) => fail(e, Some(body.path)),
    }
}

// ---------------- POST /tidy ----------------

#[derive(Deserialize)]
struct TidyBody {
    #[serde(default)]
    paths: Vec<String>,
    root: String,
    #[serde(default)]
    group_by: Vec<String>,
    #[serde(default)]
    unknown: Option<String>,
    #[serde(default)]
    recursive: bool,
    #[serde(default = "default_true")]
    dry_run: bool,
    #[serde(default)]
    on_conflict: Option<String>,
}

fn default_true() -> bool {
    true
}

async fn tidy(State(st): State<Shared>, Json(body): Json<TidyBody>) -> Response {
    use mtw_core::tidy::{Conflict, GroupBy, TidyRequest};

    if body.paths.is_empty() || body.group_by.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"code": "BAD_REQUEST",
                "message": "paths 与 group_by 都必须非空"}})),
        )
            .into_response();
    }
    let mut groups = Vec::new();
    for g in &body.group_by {
        match GroupBy::parse(g) {
            Some(x) => groups.push(x),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": {"code": "BAD_REQUEST",
                        "message": format!("不支持的 group_by: {g}")}})),
                )
                    .into_response()
            }
        }
    }
    let req = TidyRequest {
        paths: body.paths,
        root: body.root,
        group_by: groups,
        unknown: body.unknown.unwrap_or_else(|| "未知".to_string()),
        recursive: body.recursive,
        dry_run: body.dry_run,
        on_conflict: Conflict::parse(body.on_conflict.as_deref().unwrap_or("suffix")),
    };
    let dry_run = req.dry_run;
    match mtw_core::tidy::tidy(&st.lib, &req) {
        Ok(report) => {
            // 移动的每个文件把记录搬到新路径；dry_run 时文件没动，别改记录
            if !dry_run {
                for m in &report.moves {
                    if m.status == "ok" {
                        let _ = st.store.rename_record(&m.from, &m.to);
                    }
                }
            }
            Json(report).into_response()
        }
        Err(e) => fail(e, None),
    }
}

// ---------------- GET /cover ----------------

#[derive(Deserialize)]
struct CoverQuery {
    path: String,
    #[serde(default)]
    size: Option<String>,
}

async fn get_cover(
    State(st): State<Shared>,
    Query(q): Query<CoverQuery>,
    headers: HeaderMap,
) -> Response {
    let abs = match st.lib.resolve_existing(&q.path) {
        Ok(p) => p,
        Err(e) => return fail(e, Some(q.path)),
    };
    let bytes = match mtw_core::tags::cover::load(&abs) {
        Ok(Some(b)) => b,
        Ok(None) => return fail(CoreError::CoverNotFound, Some(q.path)),
        Err(e) => return fail(e, Some(q.path)),
    };
    let etag = mtw_core::tags::cover::etag(&bytes);
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == etag)
    {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    let full = q.size.as_deref() != Some("thumb");
    let body = if full {
        bytes
    } else {
        match mtw_core::tags::cover::thumbnail(&bytes, st.cover_thumb_size) {
            Ok(t) => t,
            Err(e) => return fail(e, Some(q.path)),
        }
    };
    let mime = if full {
        image_mime(&body)
    } else {
        "image/jpeg"
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (header::ETAG, etag),
            (
                header::CACHE_CONTROL,
                "private, max-age=86400, immutable".to_string(),
            ),
        ],
        body,
    )
        .into_response()
}

// ---------------- GET /stream ----------------

#[derive(Deserialize)]
struct StreamQuery {
    path: String,
}

/// Range 只支持单区间（浏览器/播放器的实际行为）。
#[derive(Debug, PartialEq, Eq)]
enum RangeSpec {
    /// 无 Range 头（或单位不是 bytes）→ 整段
    Full,
    /// 闭区间 [start, end]
    Partial { start: u64, end: u64 },
    /// 越界/格式非法 → 416
    Unsatisfiable,
}

fn parse_range(header: Option<&str>, total: u64) -> RangeSpec {
    let Some(raw) = header else {
        return RangeSpec::Full;
    };
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        // 其它单位（如 items=）不认识，按整段返回
        return RangeSpec::Full;
    };
    let Some(first) = spec.split(',').next().map(str::trim) else {
        return RangeSpec::Unsatisfiable;
    };
    let Some((start_part, end_part)) = first.split_once('-') else {
        return RangeSpec::Unsatisfiable;
    };

    // "bytes=-500"：最后 500 字节
    if start_part.is_empty() {
        let Ok(suffix) = end_part.parse::<u64>() else {
            return RangeSpec::Unsatisfiable;
        };
        if suffix == 0 || total == 0 {
            return RangeSpec::Unsatisfiable;
        }
        return RangeSpec::Partial {
            start: total.saturating_sub(suffix),
            end: total - 1,
        };
    }

    let Ok(start) = start_part.parse::<u64>() else {
        return RangeSpec::Unsatisfiable;
    };
    if start >= total {
        return RangeSpec::Unsatisfiable;
    }
    let end = if end_part.is_empty() {
        total - 1
    } else {
        match end_part.parse::<u64>() {
            Ok(v) => v.min(total - 1),
            Err(_) => return RangeSpec::Unsatisfiable,
        }
    };
    if end < start {
        return RangeSpec::Unsatisfiable;
    }
    RangeSpec::Partial { start, end }
}

/// 容器 → MIME。dsf/dff/ape/wv/mpc 浏览器解不了，但接口照样把原始字节吐出来
/// （播放器在客户端，服务端不判断能不能播）。
fn audio_mime(ext: &str) -> &'static str {
    match ext {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "m4a" | "mp4" => "audio/mp4",
        "wav" => "audio/wav",
        "aiff" | "aif" => "audio/aiff",
        "ogg" | "opus" => "audio/ogg",
        "ape" => "audio/x-ape",
        "wv" => "audio/x-wavpack",
        "mpc" => "audio/x-musepack",
        "dsf" => "audio/x-dsf",
        "dff" => "audio/x-dff",
        _ => "application/octet-stream",
    }
}

/// `GET /api/v1/stream?path=`：原样吐文件字节，支持 `Range` 以便 seek，**不转码**（§3.19）。
/// 唯一的“处理”是把 FLAC 开头的非标准 ID3v2 块切掉（D30）。
async fn stream_audio(
    State(st): State<Shared>,
    Query(q): Query<StreamQuery>,
    headers: HeaderMap,
) -> Response {
    let abs = match st.lib.resolve_existing(&q.path) {
        Ok(p) => p,
        Err(e) => return fail(e, Some(q.path)),
    };
    if abs.is_dir() {
        return fail(CoreError::PathNotDir, Some(q.path));
    }

    let ext = abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !mtw_core::ALLOW_EXT.contains(&ext.as_str()) {
        return fail(CoreError::UnsupportedFormat, Some(q.path));
    }

    let meta = match tokio::fs::metadata(&abs).await {
        Ok(m) => m,
        Err(e) => return fail(CoreError::Io(e), Some(q.path)),
    };
    let full_len = meta.len();
    // FLAC 规范里文件必须以 `fLaC` 开头，但不少工具（网易云那套）会先塞一个 ID3v2 块：
    // `<ID3v2.3 …>fLaC`。Chrome/Safari 容错能放，Firefox 直接报
    // NS_ERROR_DOM_MEDIA_METADATA_ERR（不要问为什么，它把 ID3 当 MP3 探了）。
    // 播放器只需要后面的音频字节，所以直出时把这半段非标准前缀切掉 —— 等价于
    // `ffmpeg -i in.flac -vn -acodec copy -f flac -`，但只是字节偏移，不用起进程（D30）。
    let skip = if ext == "flac" {
        flac_audio_offset(&abs, full_len).await
    } else {
        0
    };
    let total = full_len - skip;
    let mime = audio_mime(&ext);
    let last_modified = meta.modified().ok().map(|t| {
        // RFC 7231 IMF-fixdate
        httpdate_of(t)
    });

    let spec = parse_range(
        headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok()),
        total,
    );

    let (status, start, len) = match spec {
        RangeSpec::Full => (StatusCode::OK, 0, total),
        RangeSpec::Partial { start, end } => (StatusCode::PARTIAL_CONTENT, start, end - start + 1),
        RangeSpec::Unsatisfiable => {
            let mut resp = fail(CoreError::RangeNotSatisfiable, Some(q.path));
            resp.headers_mut().insert(
                header::CONTENT_RANGE,
                format!("bytes */{total}")
                    .parse()
                    .expect("content-range 由数字拼成"),
            );
            return resp;
        }
    };

    let mut file = match tokio::fs::File::open(&abs).await {
        Ok(f) => f,
        Err(e) => return fail(CoreError::Io(e), Some(q.path)),
    };
    if skip + start > 0 {
        if let Err(e) = file.seek(std::io::SeekFrom::Start(skip + start)).await {
            return fail(CoreError::Io(e), Some(q.path));
        }
    }

    // 流式：64 KiB 一块，不把整个文件读进内存（DSF 动辄几百 MB）
    let reader = file.take(len);
    let body = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(
        reader,
        64 * 1024,
    ));

    let mut resp = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .body(body)
        .expect("响应头都是常量");
    if let Some(lm) = last_modified {
        if let Ok(v) = lm.parse() {
            resp.headers_mut().insert(header::LAST_MODIFIED, v);
        }
    }
    if status == StatusCode::PARTIAL_CONTENT {
        resp.headers_mut().insert(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{total}", start + len - 1)
                .parse()
                .expect("content-range 由数字拼成"),
        );
    }
    resp
}

/// FLAC 直出时应该从哪个字节开始送：跳过开头的非标准 ID3v2 块。
/// 返回 `0` 表示原样送（没有前缀，或前缀之后不是 `fLaC`，宁可不动）。
async fn flac_audio_offset(abs: &std::path::Path, file_len: u64) -> u64 {
    let Ok(mut f) = tokio::fs::File::open(abs).await else {
        return 0;
    };
    let mut head = [0u8; 10];
    if f.read_exact(&mut head).await.is_err() {
        return 0;
    }
    let Some(skip) = mtw_core::id3_block_len(&head) else {
        return 0;
    };
    // 整块都比文件大：不是 ID3 前缀，是别的东西
    if skip >= file_len {
        return 0;
    }
    if f.seek(std::io::SeekFrom::Start(skip)).await.is_err() {
        return 0;
    }
    let mut magic = [0u8; 4];
    if f.read_exact(&mut magic).await.is_err() || &magic != b"fLaC" {
        return 0;
    }
    skip
}

/// 极简 IMF-fixdate 格式化（避免为了一行头引入 httpdate 依赖）。
fn httpdate_of(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, m, s) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    // 1970-01-01 是周四
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days.rem_euclid(7)) as usize];
    let (y, mo, d) = civil_from_days(days);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(mo - 1) as usize];
    format!("{weekday}, {d:02} {month} {y} {h:02}:{m:02}:{s:02} GMT")
}

/// Howard Hinnant 的 days → civil date。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn image_mime(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => "image/jpeg",
    }
}

// ---------------- POST /covers ----------------

#[derive(Serialize)]
struct UploadedCover {
    id: String,
    url: String,
    width: u32,
    height: u32,
    bytes: usize,
    format: String,
}

async fn post_cover(State(st): State<Shared>, mut multipart: Multipart) -> Response {
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() != Some("file") {
            continue;
        }
        let data = match field.bytes().await {
            Ok(b) => b,
            Err(e) => {
                return fail(
                    CoreError::TagWrite(format!("读取上传内容失败: {e}")),
                    None,
                )
            }
        };
        let info = match mtw_core::tags::cover::describe(&data) {
            Ok(Some(info)) => info,
            Ok(None) => return fail(CoreError::ImageInvalid, None),
            Err(e) => return fail(e, None),
        };
        if info.bytes > 20 * 1024 * 1024 {
            return fail(
                CoreError::TagWrite("图片超过 20 MiB".into()),
                None,
            );
        }
        let id = format!("u_{:x}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0));
        let dir = st.data_dir.join("covers");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return fail(CoreError::Io(e), None);
        }
        if let Err(e) = std::fs::write(dir.join(&id), &data) {
            return fail(CoreError::Io(e), None);
        }
        return Json(UploadedCover {
            url: format!("/api/v1/covers/{id}"),
            id,
            width: info.width,
            height: info.height,
            bytes: info.bytes,
            format: info.format,
        })
        .into_response();
    }
    fail(CoreError::ImageInvalid, None)
}

async fn get_uploaded_cover(
    State(st): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let path = st.data_dir.join("covers").join(safe_id(&id));
    match std::fs::read(&path) {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, image_mime(&bytes).to_string())],
            bytes,
        )
            .into_response(),
        Err(_) => fail(CoreError::CoverNotFound, None),
    }
}

async fn delete_cover(
    State(st): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let path = st.data_dir.join("covers").join(safe_id(&id));
    let _ = std::fs::remove_file(path);
    StatusCode::NO_CONTENT.into_response()
}

// ---------------- 工具 ----------------

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

const USAGE: &str = "\
mtw — Music Tag Web 后端（HTTP 契约见 docs/api.md）

用法: mtw [选项]

  --library-root <PATH>   曲库根目录（默认 $MTW_LIBRARY_ROOT，否则当前目录）
  --data-dir <PATH>       数据目录：封面暂存、缩略图缓存、SQLite（默认 $MTW_DATA_DIR 或 ./data）
  --db <PATH>             SQLite 文件（默认 <data-dir>/mtw.db，或 $MTW_DB）
  --bind <ADDR:PORT>      监听地址（默认 $MTW_BIND 或 127.0.0.1:8080）
  --root-label <TEXT>     /meta 里给用户看的名字（默认 曲库）
  --fpcalc-path <PATH>    fpcalc 可执行文件（默认 $MTW_FPCALC，再退回 PATH）
  -h, --help              显示本帮助

环境变量同样生效；**命令行优先于环境变量**。
";

#[derive(Default)]
struct Options {
    library_root: Option<String>,
    data_dir: Option<String>,
    db: Option<String>,
    bind: Option<String>,
    root_label: Option<String>,
    fpcalc_path: Option<String>,
}

/// 返回 Ok(None) 表示用户要 --help。手写解析：只有 6 个参数，不值得引入 clap。
fn parse_args() -> Result<Option<Options>, String> {
    let mut opts = Options::default();
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) => (k.to_string(), Some(v.to_string())),
            None => (arg.clone(), None),
        };
        if key == "-h" || key == "--help" {
            return Ok(None);
        }

        let mut take = |name: &str| -> Result<String, String> {
            if let Some(v) = inline.clone() {
                return Ok(v);
            }
            args.next()
                .ok_or_else(|| format!("{name} 缺少参数值（--help 看用法）"))
        };

        match key.as_str() {
            "--library-root" => opts.library_root = Some(take("--library-root")?),
            "--data-dir" => opts.data_dir = Some(take("--data-dir")?),
            "--db" => opts.db = Some(take("--db")?),
            "--bind" => opts.bind = Some(take("--bind")?),
            "--root-label" => opts.root_label = Some(take("--root-label")?),
            "--fpcalc-path" => opts.fpcalc_path = Some(take("--fpcalc-path")?),
            other => return Err(format!("未知参数: {other}（--help 看用法）")),
        }
    }
    Ok(Some(opts))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,mtw=debug".into()),
        )
        .init();

    let opts = match parse_args() {
        Ok(Some(o)) => o,
        Ok(None) => {
            println!("{USAGE}");
            return Ok(());
        }
        Err(e) => {
            eprintln!("参数错误: {e}");
            std::process::exit(2);
        }
    };
    // --fpcalc-path 落到环境变量，core 侧统一按 MTW_FPCALC 解析
    if let Some(p) = &opts.fpcalc_path {
        std::env::set_var("MTW_FPCALC", p);
    }

    let root = opts
        .library_root
        .or_else(|| std::env::var("MTW_LIBRARY_ROOT").ok())
        .unwrap_or_else(|| ".".into());
    let label = opts
        .root_label
        .or_else(|| std::env::var("MTW_ROOT_LABEL").ok())
        .unwrap_or_else(|| "曲库".into());
    let data_dir = PathBuf::from(
        opts.data_dir
            .or_else(|| std::env::var("MTW_DATA_DIR").ok())
            .unwrap_or_else(|| "./data".into()),
    );
    let bind = opts
        .bind
        .or_else(|| std::env::var("MTW_BIND").ok())
        .unwrap_or_else(|| "127.0.0.1:8080".into());

    std::fs::create_dir_all(&data_dir)?;
    let lib = Library::new(root, label)?;
    tracing::info!(root = %lib.root().display(), data = %data_dir.display(), "启动");

    let db = opts
        .db
        .or_else(|| std::env::var("MTW_DB").ok())
        .unwrap_or_else(|| data_dir.join("mtw.db").to_string_lossy().into_owned());
    let store = Arc::new(Store::open(std::path::Path::new(&db))?);
    if let Ok(n) = store.recover_dangling_jobs() {
        if n > 0 {
            tracing::warn!(count = n, "上次未完成的作业已标记为 failed");
        }
    }
    tracing::info!(db = %db, "sqlite 就绪");

    let state = Arc::new(AppState {
        lib: Arc::new(lib),
        data_dir,
        cover_thumb_size: 320,
        store,
        hub: Arc::new(jobs::JobHub::new()),
    });

    let app = router(state);
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!("listening on http://{bind}");
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{audio_mime, civil_from_days, flac_audio_offset, parse_range, RangeSpec};

    fn p(header: &str, total: u64) -> RangeSpec {
        parse_range(Some(header), total)
    }

    #[test]
    fn range_full_and_partial() {
        assert_eq!(parse_range(None, 1000), RangeSpec::Full);
        assert_eq!(p("bytes=0-99", 1000), RangeSpec::Partial { start: 0, end: 99 });
        assert_eq!(p("bytes=100-", 1000), RangeSpec::Partial { start: 100, end: 999 });
        assert_eq!(p("bytes=-100", 1000), RangeSpec::Partial { start: 900, end: 999 });
        // 末尾越界按文件长度截断
        assert_eq!(p("bytes=990-5000", 1000), RangeSpec::Partial { start: 990, end: 999 });
        // 多区间只取第一个（浏览器行为）
        assert_eq!(p("bytes=0-9,20-29", 1000), RangeSpec::Partial { start: 0, end: 9 });
    }

    #[test]
    fn range_unsatisfiable_and_ignored() {
        assert_eq!(p("bytes=1000-", 1000), RangeSpec::Unsatisfiable);
        assert_eq!(p("bytes=200-100", 1000), RangeSpec::Unsatisfiable);
        assert_eq!(p("bytes=abc", 1000), RangeSpec::Unsatisfiable);
        assert_eq!(p("bytes=-0", 1000), RangeSpec::Unsatisfiable);
        assert_eq!(p("bytes=0-", 0), RangeSpec::Unsatisfiable);
        // 非 bytes 单位：当没写 Range 处理
        assert_eq!(p("items=0-1", 1000), RangeSpec::Full);
        assert_eq!(p("garbage", 1000), RangeSpec::Full);
    }

    #[test]
    fn mime_by_container() {
        assert_eq!(audio_mime("flac"), "audio/flac");
        assert_eq!(audio_mime("mp3"), "audio/mpeg");
        assert_eq!(audio_mime("m4a"), "audio/mp4");
        assert_eq!(audio_mime("opus"), "audio/ogg");
        assert_eq!(audio_mime("dsf"), "audio/x-dsf");
        assert_eq!(audio_mime("weird"), "application/octet-stream");
    }

    #[test]
    fn dates_format_as_imf_fixdate() {
        // 2024-05-01T12:00:00Z
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_714_564_800);
        assert_eq!(super::httpdate_of(t), "Wed, 01 May 2024 12:00:00 GMT");
        assert_eq!(civil_from_days(19_844), (2024, 5, 1));
    }

    fn tmp_flac(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("mtw-{name}-{}.flac", std::process::id()));
        std::fs::write(&p, bytes).expect("写临时文件");
        p
    }

    fn id3_head(size: u32) -> [u8; 10] {
        let mut h = [0u8; 10];
        h[..3].copy_from_slice(b"ID3");
        h[3] = 3;
        for i in 0..4 {
            h[6 + i] = ((size >> (7 * (3 - i))) & 0x7f) as u8;
        }
        h
    }

    #[tokio::test]
    async fn flac_stream_skips_nonstandard_id3_prefix() {
        // `<ID3v2.3 …>fLaC`：跳过整个 ID3 块
        let mut bytes = id3_head(100).to_vec();
        bytes.extend_from_slice(&[0u8; 100]);
        bytes.extend_from_slice(b"fLaC\x00\x00\x00\x22rest");
        let len = bytes.len() as u64;
        let p = tmp_flac("id3", &bytes);
        assert_eq!(flac_audio_offset(&p, len).await, 110);
        std::fs::remove_file(&p).ok();

        // 标准 FLAC：不动
        let p = tmp_flac("plain", b"fLaC\x00\x00\x00\x22rest");
        assert_eq!(flac_audio_offset(&p, 13).await, 0);
        std::fs::remove_file(&p).ok();

        // ID3 后面不是 `fLaC`（比如 Ogg）：宁可原样送
        let mut bytes = id3_head(4).to_vec();
        bytes.extend_from_slice(b"\0\0\0\0OggS");
        let len = bytes.len() as u64;
        let p = tmp_flac("notflac", &bytes);
        assert_eq!(flac_audio_offset(&p, len).await, 0);
        std::fs::remove_file(&p).ok();
    }
}
