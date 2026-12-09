//! SQLite 持久化：`record` / `job` / `job_item` 三张表（`docs/api.md` §1.8）。
//!
//! 设计取舍：单用户场景，全部查询都是小操作，直接用一个 `Mutex<Connection>`，
//! 不做连接池（避免为 3 张表引入 sqlx/tokio 的复杂度）。所有操作都是毫秒级。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{CoreError, Result};
use crate::model::{Job, JobItem, JobProgress, Record};

pub struct Store {
    conn: Mutex<Connection>,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;

CREATE TABLE IF NOT EXISTS record (
    path       TEXT PRIMARY KEY,
    state      TEXT NOT NULL,
    source     TEXT,
    message    TEXT,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_record_path ON record(path);

CREATE TABLE IF NOT EXISTS job (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    state       TEXT NOT NULL,
    request     TEXT NOT NULL,
    progress    TEXT NOT NULL,
    error       TEXT,
    created_at  TEXT NOT NULL,
    started_at  TEXT,
    finished_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_job_created ON job(created_at DESC);

CREATE TABLE IF NOT EXISTS job_item (
    job_id     TEXT NOT NULL,
    path       TEXT NOT NULL,
    state      TEXT NOT NULL,
    source     TEXT,
    score      INTEGER,
    matched    TEXT,
    renamed_to TEXT,
    message    TEXT,
    PRIMARY KEY (job_id, path)
);
CREATE INDEX IF NOT EXISTS idx_item_state ON job_item(job_id, state);
"#;

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path).map_err(io_err)?;
        Self::init(conn)
    }

    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(io_err)?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).map_err(io_err)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| CoreError::Internal("store 锁中毒".into()))
    }

    // ---------------- record ----------------

    /// 目录前缀 → `path` 的闭开区间 `[dir/, dir0)`。
    ///
    /// 所有在 `dir` 下的路径都以 `dir/` 开头，而 `'/'`(0x2f) 比 `'0'`(0x30) 小，
    /// 所以 `path < dir + "0"` 恰好圈住整棵子树，无需转义（`LIKE` 还得处理 `%`/`_`）。
    fn subdir_range(base: &str) -> (String, String) {
        (format!("{base}/"), format!("{base}0"))
    }

    pub fn upsert_record(
        &self,
        path: &str,
        state: &str,
        source: Option<&str>,
        message: Option<&str>,
    ) -> Result<()> {
        let now = crate::now_rfc3339();
        self.lock()?
            .execute(
                "INSERT INTO record(path, state, source, message, updated_at)
                 VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(path) DO UPDATE SET
                   state=excluded.state, source=excluded.source,
                   message=excluded.message, updated_at=excluded.updated_at",
                params![path, state, source, message, now],
            )
            .map_err(io_err)?;
        Ok(())
    }

    /// 文件被改名/移动后，把它的记录搬到新路径。
    ///
    /// 旧行不存在时直接返回（不在目标路径上凭空造一条 `ok`）；目标路径上已有记录时
    /// 以旧行为准覆盖（旧行代表文件的真实历史）。调用方应在搬完之后再 `upsert_record`
    /// 写本次结果，否则旧内容会盖掉刚写入的状态。
    pub fn rename_record(&self, from: &str, to: &str) -> Result<()> {
        if from == to {
            return Ok(());
        }
        let now = crate::now_rfc3339();
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(io_err)?;
        let old: Option<(String, Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT state, source, message FROM record WHERE path = ?1",
                params![from],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(io_err)?;
        let Some((state, source, message)) = old else {
            return Ok(());
        };
        tx.execute(
            "INSERT INTO record(path, state, source, message, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET
               state=excluded.state, source=excluded.source,
               message=excluded.message, updated_at=excluded.updated_at",
            params![to, state, source, message, now],
        )
        .map_err(io_err)?;
        tx.execute("DELETE FROM record WHERE path = ?1", params![from])
            .map_err(io_err)?;
        tx.commit().map_err(io_err)?;
        Ok(())
    }

    /// 给目录列表批量取记录（避免 N+1）。
    ///
    /// 用 `path` 的区间查询而不是 `LIKE 'dir/%'`：SQLite 的 LIKE 默认大小写不敏感，
    /// 走不了 `path` 上的索引（实测 10 万行 19ms → 区间查询 0.06ms）。
    /// 只返回本层（`base/<name>`，不含更深）这层过滤也下推到 SQL。
    pub fn records_in_dir(&self, dir_prefix: &str) -> Result<HashMap<String, Record>> {
        let conn = self.lock()?;
        let base = dir_prefix.trim_end_matches('/');
        let (lo, hi) = Self::subdir_range(base);
        let mut stmt = conn
            .prepare(
                "SELECT path, state, source, message, updated_at FROM record
                 WHERE path >= ?1 AND path < ?2 AND instr(substr(path, ?3), '/') = 0",
            )
            .map_err(io_err)?;
        let rows = stmt
            .query_map(params![lo, hi, base.len() as i64 + 2], |r| {
                Ok::<_, rusqlite::Error>(Record {
                    path: r.get(0)?,
                    state: r.get(1)?,
                    source: r.get(2)?,
                    message: r.get(3)?,
                    updated_at: r.get(4)?,
                    missing: false,
                })
            })
            .map_err(io_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(io_err)?;
        Ok(rows.into_iter().map(|rec| (rec.path.clone(), rec)).collect())
    }

    pub fn records_page(
        &self,
        prefix: &str,
        state: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<(u64, Vec<Record>)> {
        let conn = self.lock()?;
        let (lo, hi) = Self::subdir_range(prefix.trim_end_matches('/'));
        let total: u64 = match state {
            Some(s) => conn.query_row(
                "SELECT COUNT(*) FROM record WHERE path >= ?1 AND path < ?2 AND state = ?3",
                params![lo, hi, s],
                |r| r.get(0),
            ),
            None => conn.query_row(
                "SELECT COUNT(*) FROM record WHERE path >= ?1 AND path < ?2",
                params![lo, hi],
                |r| r.get(0),
            ),
        }
        .map_err(io_err)?;

        let offset = (page.max(1) - 1) * page_size;
        let mut sql = String::from(
            "SELECT path, state, source, message, updated_at FROM record
             WHERE path >= ?1 AND path < ?2",
        );
        if state.is_some() {
            sql.push_str(" AND state = ?3");
        }
        sql.push_str(" ORDER BY updated_at DESC LIMIT ?4 OFFSET ?5");

        let mut stmt = conn.prepare(&sql).map_err(io_err)?;
        let mut rows = match state {
            Some(s) => stmt.query(params![lo, hi, s, page_size, offset]),
            None => stmt.query(params![lo, hi, "", page_size, offset]),
        }
        .map_err(io_err)?;

        let mut items = Vec::new();
        while let Some(r) = rows.next().map_err(io_err)? {
            let path: String = r.get(0).map_err(io_err)?;
            items.push(Record {
                missing: false,
                path,
                state: r.get(1).map_err(io_err)?,
                source: r.get(2).map_err(io_err)?,
                message: r.get(3).map_err(io_err)?,
                updated_at: r.get(4).map_err(io_err)?,
            });
        }
        Ok((total, items))
    }

    // ---------------- job ----------------

    #[allow(clippy::too_many_arguments)]
    pub fn job_create(&self, job: &Job) -> Result<()> {
        self.lock()?
            .execute(
                "INSERT INTO job(id, kind, state, request, progress, error, created_at, started_at, finished_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, NULL, ?6, NULL, NULL)",
                params![
                    job.id,
                    job.kind,
                    job.state,
                    serde_json::to_string(&job.request).unwrap_or_default(),
                    serde_json::to_string(&job.progress).unwrap_or_default(),
                    job.created_at
                ],
            )
            .map_err(io_err)?;
        Ok(())
    }

    pub fn job_update(&self, id: &str, progress: &JobProgress) -> Result<()> {
        self.lock()?
            .execute(
                "UPDATE job SET progress = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(progress).unwrap_or_default()],
            )
            .map_err(io_err)?;
        Ok(())
    }

    pub fn job_started(&self, id: &str) -> Result<()> {
        self.lock()?
            .execute(
                "UPDATE job SET state = 'running', started_at = ?2 WHERE id = ?1",
                params![id, crate::now_rfc3339()],
            )
            .map_err(io_err)?;
        Ok(())
    }

    pub fn job_finished(&self, id: &str, state: &str, error: Option<&str>) -> Result<()> {
        self.lock()?
            .execute(
                "UPDATE job SET state = ?2, error = ?3, finished_at = ?4 WHERE id = ?1",
                params![id, state, error, crate::now_rfc3339()],
            )
            .map_err(io_err)?;
        Ok(())
    }

    pub fn job_get(&self, id: &str) -> Result<Option<Job>> {
        let conn = self.lock()?;
        let row = conn
            .query_row(
                "SELECT id, kind, state, request, progress, error, created_at, started_at, finished_at
                 FROM job WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, Option<String>>(8)?,
                    ))
                },
            )
            .optional()
            .map_err(io_err)?;
        Ok(row.map(|(id, kind, state, request, progress, error, created_at, started_at, finished_at)| {
            Job {
                id,
                kind,
                state,
                request: serde_json::from_str(&request).unwrap_or(serde_json::Value::Null),
                progress: serde_json::from_str(&progress).unwrap_or_default(),
                error: error.map(|m| crate::model::ErrorBody {
                    error: crate::model::ErrorDetail {
                        code: "JOB_FAILED".to_string(),
                        message: m,
                        path: None,
                    },
                }),
                created_at,
                started_at,
                finished_at,
            }
        }))
    }

    pub fn jobs_page(
        &self,
        kind: Option<&str>,
        state: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<(u64, Vec<Job>)> {
        let mut where_sql = String::from(" WHERE 1=1");
        let mut args: Vec<String> = Vec::new();
        if let Some(k) = kind {
            where_sql.push_str(" AND kind = ?");
            args.push(k.to_string());
        }
        if let Some(s) = state {
            where_sql.push_str(" AND state = ?");
            args.push(s.to_string());
        }
        let (total, ids) = {
            let conn = self.lock()?;
            let count_sql = format!("SELECT COUNT(*) FROM job{where_sql}");
            let total: u64 = conn
                .query_row(&count_sql, rusqlite::params_from_iter(args.iter()), |r| r.get(0))
                .map_err(io_err)?;
            let list_sql = format!(
                "SELECT id FROM job{where_sql} ORDER BY created_at DESC LIMIT {page_size} OFFSET {}",
                (page.max(1) - 1) * page_size
            );
            let mut stmt = conn.prepare(&list_sql).map_err(io_err)?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(args.iter()), |r| r.get::<_, String>(0))
                .map_err(io_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(io_err)?;
            (total, rows)
        };
        let mut jobs = Vec::new();
        for id in ids {
            if let Some(j) = self.job_get(&id)? {
                jobs.push(j);
            }
        }
        Ok((total, jobs))
    }

    /// 启动时把上次进程里没跑完的作业标记为失败（进程内队列不跨重启）。
    pub fn recover_dangling_jobs(&self) -> Result<usize> {
        let now = crate::now_rfc3339();
        let n = self
            .lock()?
            .execute(
                "UPDATE job SET state='failed', error=?1, finished_at=?2
                 WHERE state IN ('queued','running')",
                params!["进程重启，作业中断", now],
            )
            .map_err(io_err)?;
        Ok(n)
    }

    // ---------------- job_item ----------------

    pub fn job_items_init(&self, job_id: &str, paths: &[String]) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(io_err)?;
        {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO job_item(job_id, path, state) VALUES(?1, ?2, 'pending')")
                .map_err(io_err)?;
            for p in paths {
                stmt.execute(params![job_id, p]).map_err(io_err)?;
            }
        }
        tx.commit().map_err(io_err)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn job_item_update(
        &self,
        job_id: &str,
        path: &str,
        state: &str,
        source: Option<&str>,
        score: Option<i32>,
        matched: Option<&serde_json::Value>,
        renamed_to: Option<&str>,
        message: Option<&str>,
    ) -> Result<()> {
        self.lock()?
            .execute(
                "UPDATE job_item SET state=?3, source=?4, score=?5, matched=?6, renamed_to=?7, message=?8
                 WHERE job_id=?1 AND path=?2",
                params![
                    job_id,
                    path,
                    state,
                    source,
                    score,
                    matched.map(|m| m.to_string()),
                    renamed_to,
                    message
                ],
            )
            .map_err(io_err)?;
        Ok(())
    }

    pub fn job_items_page(
        &self,
        job_id: &str,
        state: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<(u64, Vec<JobItem>)> {
        let conn = self.lock()?;
        let (total, items) = match state {
            Some(s) => {
                let total: u64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM job_item WHERE job_id=?1 AND state=?2",
                        params![job_id, s],
                        |r| r.get(0),
                    )
                    .map_err(io_err)?;
                let mut stmt = conn
                    .prepare(
                        "SELECT path, state, source, score, matched, renamed_to, message
                         FROM job_item WHERE job_id=?1 AND state=?2 ORDER BY path
                         LIMIT ?3 OFFSET ?4",
                    )
                    .map_err(io_err)?;
                let rows = stmt
                    .query_map(
                        params![job_id, s, page_size, (page.max(1) - 1) * page_size],
                        map_item,
                    )
                    .map_err(io_err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(io_err)?;
                (total, rows)
            }
            None => {
                let total: u64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM job_item WHERE job_id=?1",
                        params![job_id],
                        |r| r.get(0),
                    )
                    .map_err(io_err)?;
                let mut stmt = conn
                    .prepare(
                        "SELECT path, state, source, score, matched, renamed_to, message
                         FROM job_item WHERE job_id=?1 ORDER BY path LIMIT ?2 OFFSET ?3",
                    )
                    .map_err(io_err)?;
                let rows = stmt
                    .query_map(
                        params![job_id, page_size, (page.max(1) - 1) * page_size],
                        map_item,
                    )
                    .map_err(io_err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(io_err)?;
                (total, rows)
            }
        };
        Ok((total, items))
    }
}

fn map_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<JobItem> {
    let matched: Option<String> = r.get(4)?;
    Ok(JobItem {
        path: r.get(0)?,
        state: r.get(1)?,
        source: r.get(2)?,
        score: r.get(3)?,
        matched: matched.and_then(|m| serde_json::from_str(&m).ok()),
        renamed_to: r.get(5)?,
        message: r.get(6)?,
    })
}

fn io_err(e: rusqlite::Error) -> CoreError {
    CoreError::Internal(format!("sqlite: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_upsert_and_dir_listing() {
        let st = Store::open_memory().unwrap();
        st.upsert_record("/a/x.flac", "ok", Some("netease"), None).unwrap();
        st.upsert_record("/a/y.flac", "failed", None, Some("没找到")).unwrap();
        st.upsert_record("/a/sub/z.flac", "ok", None, None).unwrap();

        let map = st.records_in_dir("/a").unwrap();
        assert_eq!(map.len(), 2, "只应返回本层");
        assert_eq!(map["/a/x.flac"].state, "ok");
        assert_eq!(map["/a/y.flac"].state, "failed");

        // 再写一次是更新而不是新增
        st.upsert_record("/a/x.flac", "skipped", None, None).unwrap();
        let map = st.records_in_dir("/a").unwrap();
        assert_eq!(map["/a/x.flac"].state, "skipped");
    }

    #[test]
    fn rename_record_moves_row() {
        let st = Store::open_memory().unwrap();

        // 没有旧行 → 什么都不做
        st.rename_record("/a/none.flac", "/b/none.flac").unwrap();
        assert!(st.records_in_dir("/b").unwrap().is_empty());

        st.upsert_record("/a/x.flac", "ok", Some("netease"), None).unwrap();
        st.rename_record("/a/x.flac", "/b/x.flac").unwrap();

        assert!(st.records_in_dir("/a").unwrap().is_empty(), "旧行应被删掉");
        let map = st.records_in_dir("/b").unwrap();
        assert_eq!(map["/b/x.flac"].state, "ok");
        assert_eq!(map["/b/x.flac"].source.as_deref(), Some("netease"));

        // 同一路径 rename 是空操作
        st.rename_record("/b/x.flac", "/b/x.flac").unwrap();
        assert_eq!(st.records_in_dir("/b").unwrap().len(), 1);
    }

    #[test]
    fn records_in_dir_does_not_treat_names_as_patterns() {
        let st = Store::open_memory().unwrap();
        st.upsert_record("/a/x_1%.flac", "ok", None, None).unwrap();
        st.upsert_record("/a/xa1b.flac", "ok", None, None).unwrap();
        st.upsert_record("/a/sub/deep.flac", "ok", None, None).unwrap();
        st.upsert_record("/ab/other.flac", "ok", None, None).unwrap();

        // `_` / `%` 不当通配符，深层与本层以外的目录也不混进来
        let map = st.records_in_dir("/a").unwrap();
        assert_eq!(map.len(), 2, "{map:?}");
        assert!(map.contains_key("/a/x_1%.flac"));
        assert!(map.contains_key("/a/xa1b.flac"));

        // 带尾斜杠等价
        assert_eq!(st.records_in_dir("/a/").unwrap().len(), 2);
        // 根目录没有本层记录（都是更深层的）
        assert!(st.records_in_dir("/").unwrap().is_empty());
        // 前缀查询（records 页）仍包含深层
        assert_eq!(st.records_page("/a", None, 1, 10).unwrap().0, 3);
    }

    #[test]
    fn records_page_filters() {
        let st = Store::open_memory().unwrap();
        for i in 0..5 {
            let p = format!("/a/{i}.flac");
            st.upsert_record(&p, if i % 2 == 0 { "ok" } else { "failed" }, None, None)
                .unwrap();
        }
        let (total, items) = st.records_page("/a", None, 1, 10).unwrap();
        assert_eq!(total, 5);
        assert_eq!(items.len(), 5);
        let (total_failed, failed) = st.records_page("/a", Some("failed"), 1, 10).unwrap();
        assert_eq!(total_failed, 2);
        assert_eq!(failed.len(), 2);
    }

    #[test]
    fn dangling_jobs_recovered() {
        let st = Store::open_memory().unwrap();
        for (id, state) in [("a", "queued"), ("b", "running"), ("c", "done")] {
            st.job_create(&Job {
                id: id.into(),
                kind: "autotag".into(),
                state: state.into(),
                request: serde_json::json!({}),
                progress: JobProgress::default(),
                error: None,
                created_at: crate::now_rfc3339(),
                started_at: None,
                finished_at: None,
            })
            .unwrap();
        }
        assert_eq!(st.recover_dangling_jobs().unwrap(), 2);
        assert_eq!(st.job_get("a").unwrap().unwrap().state, "failed");
        assert_eq!(st.job_get("c").unwrap().unwrap().state, "done");
    }

    #[test]
    fn job_lifecycle() {
        let st = Store::open_memory().unwrap();
        let job = Job {
            id: "j1".into(),
            kind: "autotag".into(),
            state: "queued".into(),
            request: serde_json::json!({"paths":["/a"]}),
            progress: JobProgress {
                total: 2,
                done: 0,
                ok: 0,
                failed: 0,
                skipped: 0,
            },
            error: None,
            created_at: crate::now_rfc3339(),
            started_at: None,
            finished_at: None,
        };
        st.job_create(&job).unwrap();
        st.job_items_init("j1", &["/a/x.flac".into(), "/a/y.flac".into()])
            .unwrap();
        st.job_started("j1").unwrap();

        st.job_item_update("j1", "/a/x.flac", "ok", Some("netease"), Some(6), None, None, None)
            .unwrap();
        st.job_item_update("j1", "/a/y.flac", "skipped", None, None, None, None, Some("未命中"))
            .unwrap();

        let mut p = job.progress.clone();
        p.done = 2;
        p.ok = 1;
        p.skipped = 1;
        st.job_update("j1", &p).unwrap();
        st.job_finished("j1", "done", None).unwrap();

        let got = st.job_get("j1").unwrap().unwrap();
        assert_eq!(got.state, "done");
        assert_eq!(got.progress.done, 2);
        assert_eq!(got.progress.ok, 1);

        let (total, items) = st.job_items_page("j1", Some("ok"), 1, 10).unwrap();
        assert_eq!(total, 1);
        assert_eq!(items[0].source.as_deref(), Some("netease"));
        assert_eq!(items[0].score, Some(6));

        let (all, _) = st.jobs_page(Some("autotag"), None, 1, 10).unwrap();
        assert_eq!(all, 1);
    }
}
