//! 作业队列 + SSE 广播（`docs/api.md` §3.12–§3.16）。
//!
//! 单进程内跑：`tokio::spawn` + `for_each_concurrent(4)`，进度写 SQLite 并广播事件。
//! 取消用 `AtomicBool`，已开始的单个文件允许跑完（文档语义）。

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::stream::{self, StreamExt};
use tokio::sync::broadcast;

use mtw_core::autotag::{self, AutotagConfig};
use mtw_core::fs::FileIdentity;
use mtw_core::model::{CoverSpec, Job, JobProgress, TagPatch, WriteRequest};
use mtw_core::{Library, Store};

/// 一条 SSE 事件。
#[derive(Debug, Clone)]
pub struct Event {
    pub event: &'static str,
    pub data: String,
}

pub struct JobHub {
    channels: Mutex<HashMap<String, broadcast::Sender<Event>>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl JobHub {
    pub fn new() -> Self {
        Self {
            channels: Mutex::new(HashMap::new()),
            cancels: Mutex::new(HashMap::new()),
        }
    }

    /// 为一个新作业建立事件通道与取消标记。
    pub fn register(&self, id: &str) {
        let (tx, _) = broadcast::channel(256);
        self.channels.lock().unwrap().insert(id.to_string(), tx);
        self.cancels
            .lock()
            .unwrap()
            .insert(id.to_string(), Arc::new(AtomicBool::new(false)));
    }

    pub fn subscribe(&self, id: &str) -> Option<broadcast::Receiver<Event>> {
        self.channels.lock().unwrap().get(id).map(|tx| tx.subscribe())
    }

    pub fn cancel(&self, id: &str) -> bool {
        match self.cancels.lock().unwrap().get(id) {
            Some(flag) => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    pub fn cancel_flag(&self, id: &str) -> Option<Arc<AtomicBool>> {
        self.cancels.lock().unwrap().get(id).cloned()
    }

    pub fn emit(&self, id: &str, event: &'static str, payload: impl serde::Serialize) {
        let data = serde_json::to_string(&payload).unwrap_or_default();
        let ev = Event { event, data };
        if let Some(tx) = self.channels.lock().unwrap().get(id) {
            let _ = tx.send(ev);
        }
    }

    /// 作业结束：发 done 事件并释放通道（保留 cancel 标记以便查询）。
    pub fn finish(&self, id: &str, payload: impl serde::Serialize) {
        self.emit(id, "done", payload);
    }
}

impl Default for JobHub {
    fn default() -> Self {
        Self::new()
    }
}

/// 启动一个自动刮削作业（立即返回，后台执行）。
pub fn spawn_autotag(
    hub: Arc<JobHub>,
    store: Arc<Store>,
    library: Arc<Library>,
    job_id: String,
    paths: Vec<String>,
    cfg: AutotagConfig,
) {
    hub.register(&job_id);
    let progress = Arc::new(Mutex::new(JobProgress {
        total: paths.len(),
        ..Default::default()
    }));

    tokio::spawn(async move {
        let _ = store.job_started(&job_id);
        hub.emit(&job_id, "progress", progress.lock().unwrap().clone());

        let cancel = hub.cancel_flag(&job_id);
        let cancel2 = cancel.clone();
        let hub2 = hub.clone();
        let store2 = store.clone();
        let library2 = library.clone();
        let job_id2 = job_id.clone();
        let progress2 = progress.clone();
        let cfg = Arc::new(cfg);

        stream::iter(paths)
            .for_each_concurrent(4, move |rel| {
                let hub = hub2.clone();
                let store = store2.clone();
                let library = library2.clone();
                let job_id = job_id2.clone();
                let progress = progress2.clone();
                let cfg = cfg.clone();
                let cancel = cancel2.clone();
                async move {
                    if cancel.as_ref().map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
                        return;
                    }
                    let abs = match library.resolve_existing(&rel) {
                        Ok(p) => p,
                        Err(e) => {
                            record_item(
                                &store, &hub, &job_id, &progress, &rel, "failed", None, None, None,
                                Some(&format!("路径不可用: {e}")),
                            );
                            return;
                        }
                    };
                    let outcome = autotag::run_file(&abs, &rel, &cfg).await;
                    let matched = outcome.matched.clone();
                    // 模板改名后 record 跟到新路径（job_item 仍用提交时的 rel，那是本次作业的键）
                    let record_path = outcome
                        .renamed_to
                        .as_deref()
                        .map(|p| library.relative(Path::new(p)))
                        .unwrap_or_else(|| rel.clone());
                    record_item(
                        &store,
                        &hub,
                        &job_id,
                        &progress,
                        &rel,
                        outcome.state,
                        outcome.source.as_deref(),
                        outcome.score,
                        matched,
                        outcome.message.as_deref(),
                    );
                    // 单文件记录（供 fs/list 角标）：先搬旧行，再写本次结果
                    if record_path != rel {
                        let _ = store.rename_record(&rel, &record_path);
                    }
                    let final_abs = outcome
                        .renamed_to
                        .as_deref()
                        .map(Path::new)
                        .unwrap_or(abs.as_path());
                    let _ = store.upsert_record(
                        &record_path,
                        outcome.state,
                        outcome.source.as_deref(),
                        outcome.message.as_deref(),
                        FileIdentity::stat(final_abs),
                    );
                }
            })
            .await;

        let final_progress = progress.lock().unwrap().clone();
        let state = if cancel.as_ref().map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
            "canceled"
        } else {
            "done"
        };
        let _ = store.job_finished(&job_id, state, None);
        hub.finish(
            &job_id,
            serde_json::json!({
                "state": state,
                "finished_at": mtw_core::now_rfc3339(),
                "progress": final_progress,
            }),
        );
    });
}

/// 批量写标签作业：同一份 patch/cover 应用到一批文件。
pub struct BatchSpec {
    pub patch: TagPatch,
    pub cover: CoverSpec,
    pub rename: bool,
    pub dry_run: bool,
    pub strip_id3: bool,
}

pub fn spawn_batch(
    hub: Arc<JobHub>,
    store: Arc<Store>,
    library: Arc<Library>,
    job_id: String,
    paths: Vec<String>,
    spec: BatchSpec,
    upload_dir: std::path::PathBuf,
) {
    hub.register(&job_id);
    let progress = Arc::new(Mutex::new(JobProgress {
        total: paths.len(),
        ..Default::default()
    }));

    tokio::spawn(async move {
        let _ = store.job_started(&job_id);
        hub.emit(&job_id, "progress", progress.lock().unwrap().clone());

        // 封面只解析一次（同一份 cover 应用到整批）
        let cover = match mtw_core::tags::cover::resolve(&spec.cover, Some(&upload_dir)).await {
            Ok(c) => c,
            Err(e) => {
                let _ = store.job_finished(&job_id, "failed", Some(&format!("封面处理失败: {e}")));
                hub.finish(&job_id, serde_json::json!({"state": "failed", "error": e.to_string()}));
                return;
            }
        };
        let spec = Arc::new(spec);
        let cover = Arc::new(cover);
        let cancel = hub.cancel_flag(&job_id);
        let cancel2 = cancel.clone();
        let hub2 = hub.clone();
        let store2 = store.clone();
        let library2 = library.clone();
        let job_id2 = job_id.clone();
        let progress2 = progress.clone();

        stream::iter(paths)
            .for_each_concurrent(4, move |rel| {
                let hub = hub2.clone();
                let store = store2.clone();
                let library = library2.clone();
                let job_id = job_id2.clone();
                let progress = progress2.clone();
                let spec = spec.clone();
                let cover = cover.clone();
                let cancel = cancel2.clone();
                async move {
                    if cancel.as_ref().map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
                        return;
                    }
                    let (state, message) = match library.resolve_existing(&rel) {
                        Ok(abs) => {
                            let req = WriteRequest {
                                patch: spec.patch.clone(),
                                cover: spec.cover.clone(),
                                rename: spec.rename,
                                dry_run: spec.dry_run,
                                strip_id3: spec.strip_id3,
                            };
                            match mtw_core::tags::write(&abs, &req, &cover) {
                                Ok(r) => {
                                    if !spec.dry_run {
                                        let record_path = r
                                            .renamed_to
                                            .as_deref()
                                            .map(|p| library.relative(Path::new(p)))
                                            .unwrap_or_else(|| rel.clone());
                                        // 先搬旧行，再写本次结果
                                        if record_path != rel {
                                            let _ = store.rename_record(&rel, &record_path);
                                        }
                                        let final_abs = r
                                            .renamed_to
                                            .as_deref()
                                            .map(Path::new)
                                            .unwrap_or(abs.as_path());
                                        let _ = store.upsert_record(
                                            &record_path,
                                            "ok",
                                            None,
                                            None,
                                            FileIdentity::stat(final_abs),
                                        );
                                    }
                                    let msg = if r.warnings.is_empty() {
                                        None
                                    } else {
                                        Some(r.warnings.join("; "))
                                    };
                                    ("ok", msg)
                                }
                                Err(e) => ("failed", Some(e.to_string())),
                            }
                        }
                        Err(e) => ("failed", Some(format!("路径不可用: {e}"))),
                    };
                    record_item(
                        &store, &hub, &job_id, &progress, &rel, state, None, None, None,
                        message.as_deref(),
                    );
                }
            })
            .await;

        let final_progress = progress.lock().unwrap().clone();
        let state = if cancel.as_ref().map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
            "canceled"
        } else {
            "done"
        };
        let _ = store.job_finished(&job_id, state, None);
        hub.finish(
            &job_id,
            serde_json::json!({
                "state": state,
                "finished_at": mtw_core::now_rfc3339(),
                "progress": final_progress,
            }),
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn record_item(
    store: &Store,
    hub: &JobHub,
    job_id: &str,
    progress: &Arc<Mutex<JobProgress>>,
    rel: &str,
    state: &str,
    source: Option<&str>,
    score: Option<i32>,
    matched: Option<serde_json::Value>,
    message: Option<&str>,
) {
    let _ = store.job_item_update(job_id, rel, state, source, score, matched.as_ref(), None, message);
    let p = {
        let mut g = progress.lock().unwrap();
        g.done += 1;
        match state {
            "ok" => g.ok += 1,
            "failed" => g.failed += 1,
            _ => g.skipped += 1,
        }
        g.clone()
    };
    let _ = store.job_update(job_id, &p);
    hub.emit(
        job_id,
        "item",
        serde_json::json!({
            "path": rel,
            "state": state,
            "source": source,
            "score": score,
            "matched": matched,
            "message": message,
        }),
    );
    hub.emit(job_id, "progress", &p);
}

/// 判断作业是否已结束（用于 SSE 首帧判断）。
pub fn is_finished(job: &Job) -> bool {
    matches!(job.state.as_str(), "done" | "failed" | "canceled")
}
