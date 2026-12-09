//! SQLite 持久化：`record` / `job` / `job_item` 三张表（`docs/api.md` §1.8）。
//!
//! 设计取舍：单用户场景，全部查询都是小操作，直接用一个 `Mutex<Connection>`，
//! 不做连接池（避免为 3 张表引入 sqlx/tokio 的复杂度）。所有操作都是毫秒级。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::error::{CoreError, Result};
use crate::fs::FileIdentity;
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
    updated_at TEXT NOT NULL,
    -- 文件身份（D33）：`mv` 走了以后靠它把记录认回来
    dev        INTEGER,
    ino        INTEGER,
    size_bytes INTEGER,
    mtime_ns   INTEGER
);
CREATE INDEX IF NOT EXISTS idx_record_path ON record(path);
CREATE INDEX IF NOT EXISTS idx_record_inode ON record(dev, ino);
CREATE INDEX IF NOT EXISTS idx_record_content ON record(size_bytes, mtime_ns);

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
        // 老库的 record 没有身份列（升级到 D33 之前的库）：不写迁移，直接丢掉
        // —— 「历史的都当未刮削状态」，比去 stat 全库补身份更简单也更诚实。
        if Self::record_is_legacy(&conn) {
            conn.execute_batch("DROP TABLE IF EXISTS record").map_err(io_err)?;
        }
        conn.execute_batch(SCHEMA).map_err(io_err)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// `record` 表存在但没有 `dev` 列 → 旧结构（D33 之前的库）。
    fn record_is_legacy(conn: &Connection) -> bool {
        let Ok(mut stmt) = conn.prepare("PRAGMA table_info(record)") else {
            return false;
        };
        let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) else {
            return false;
        };
        let mut has_any = false;
        let mut has_dev = false;
        for name in rows.flatten() {
            has_any = true;
            has_dev |= name == "dev";
        }
        has_any && !has_dev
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

    /// 写/更新单文件记录。`id` 是写完标签后 `stat` 到的文件身份，用来支持
    /// 「文件被 `mv` 走后把记录认回来」（`adopt_records`）。
    pub fn upsert_record(
        &self,
        path: &str,
        state: &str,
        source: Option<&str>,
        message: Option<&str>,
        id: Option<FileIdentity>,
    ) -> Result<()> {
        let now = crate::now_rfc3339();
        self.lock()?
            .execute(
                "INSERT INTO record(path, state, source, message, updated_at, dev, ino, size_bytes, mtime_ns)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(path) DO UPDATE SET
                   state=excluded.state, source=excluded.source,
                   message=excluded.message, updated_at=excluded.updated_at,
                   dev=excluded.dev, ino=excluded.ino,
                   size_bytes=excluded.size_bytes, mtime_ns=excluded.mtime_ns",
                params![
                    path,
                    state,
                    source,
                    message,
                    now,
                    id.map(|i| i.dev),
                    id.map(|i| i.ino),
                    id.map(|i| i.size_bytes),
                    id.map(|i| i.mtime_ns)
                ],
            )
            .map_err(io_err)?;
        Ok(())
    }

    /// 文件被删掉后清掉它的记录。
    pub fn delete_record(&self, path: &str) -> Result<()> {
        self.lock()?
            .execute("DELETE FROM record WHERE path = ?1", params![path])
            .map_err(io_err)?;
        Ok(())
    }

    /// 给一批路径查出「哪些已经有记录」（全库 reconcile 用）。
    pub fn record_paths(&self, paths: &[String]) -> Result<std::collections::HashSet<String>> {
        const CHUNK: usize = 500;
        let conn = self.lock()?;
        let mut out = std::collections::HashSet::new();
        for chunk in paths.chunks(CHUNK) {
            let mut sql = String::from("SELECT path FROM record WHERE path IN (");
            for i in 0..chunk.len() {
                if i > 0 {
                    sql.push(',');
                }
                sql.push('?');
            }
            sql.push(')');
            let mut stmt = conn.prepare(&sql).map_err(io_err)?;
            let rows = stmt
                .query_map(params_from_iter(chunk.iter()), |r| r.get::<_, String>(0))
                .map_err(io_err)?;
            for row in rows {
                out.insert(row.map_err(io_err)?);
            }
        }
        Ok(out)
    }

    /// 按一批具体路径取记录（递归平铺列表用：要的是散落在不同子目录里的文件）。
    pub fn records_for(&self, paths: &[String]) -> Result<HashMap<String, Record>> {
        const CHUNK: usize = 500;
        let mut out = HashMap::new();
        if paths.is_empty() {
            return Ok(out);
        }
        let conn = self.lock()?;
        for chunk in paths.chunks(CHUNK) {
            let mut sql = String::from(
                "SELECT path, state, source, message, updated_at FROM record WHERE path IN (",
            );
            for i in 0..chunk.len() {
                if i > 0 {
                    sql.push(',');
                }
                sql.push('?');
            }
            sql.push(')');
            let mut stmt = conn.prepare(&sql).map_err(io_err)?;
            let mut rows = stmt.query(params_from_iter(chunk.iter())).map_err(io_err)?;
            while let Some(r) = rows.next().map_err(io_err)? {
                let rec = Record {
                    path: r.get(0).map_err(io_err)?,
                    state: r.get(1).map_err(io_err)?,
                    source: r.get(2).map_err(io_err)?,
                    message: r.get(3).map_err(io_err)?,
                    updated_at: r.get(4).map_err(io_err)?,
                    missing: false,
                };
                out.insert(rec.path.clone(), rec);
            }
        }
        Ok(out)
    }

    /// 把「旧路径已消失、身份一致」的记录认领给新路径（D33）。
    ///
    /// `ids` 是「新路径 → 当前身份」，调用方只传**还没有记录**的条目。
    /// `is_gone` 判断一条记录里的旧路径是否已不存在 —— 只有旧文件消失时才认领，
    /// 否则 `cp -p` 出来的副本会把原件的记录抢走；顺带避开了 inode 复用。
    ///
    /// 匹配顺序：`(dev, ino)`（同盘 `mv`：inode 不变）→ `(size, mtime_ns)`
    /// （跨盘 `mv`：换 inode 但保留大小与 mtime）。
    ///
    /// 返回 `(旧路径, 新路径, 记录)`；`dry_run` 只报告，不改库。
    pub fn adopt_records<F>(
        &self,
        ids: &HashMap<String, FileIdentity>,
        is_gone: F,
        dry_run: bool,
    ) -> Result<Vec<(String, String, Record)>>
    where
        F: Fn(&str) -> bool,
    {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        const CHUNK: usize = 300; // 每批 600 个参数，避开 SQLITE_MAX_VARIABLE_NUMBER

        let target: Vec<(&String, &FileIdentity)> = ids.iter().collect();
        let mut found: HashMap<String, (String, Record)> = HashMap::new(); // 新路径 → (旧路径, 记录)

        let mut by_inode: Vec<(String, FileIdentity)> = Vec::new();
        let mut by_content: Vec<(String, FileIdentity)> = Vec::new();
        for (path, id) in &target {
            if id.has_inode() {
                by_inode.push(((*path).clone(), **id));
            }
            by_content.push(((*path).clone(), **id));
        }

        let conn = self.lock()?;
        // ① inode 精确命中
        for chunk in by_inode.chunks(CHUNK) {
            let mut sql = String::from(
                "SELECT path, state, source, message, updated_at, dev, ino, size_bytes, mtime_ns FROM record WHERE (dev, ino) IN (VALUES ",
            );
            let mut args: Vec<i64> = Vec::with_capacity(chunk.len() * 2);
            for (i, (_, id)) in chunk.iter().enumerate() {
                if i > 0 {
                    sql.push(',');
                }
                sql.push_str("(?,?)");
                args.push(id.dev);
                args.push(id.ino);
            }
            sql.push(')');
            collect_candidates(&conn, &sql, args, chunk, true, &mut found)?;
        }

        // ② (size, mtime) 兜底：只给还没点到的条目
        let rest: Vec<(String, FileIdentity)> = by_content
            .into_iter()
            .filter(|(p, _)| !found.contains_key(p))
            .collect();
        for chunk in rest.chunks(CHUNK) {
            let mut sql = String::from(
                "SELECT path, state, source, message, updated_at, dev, ino, size_bytes, mtime_ns FROM record WHERE (size_bytes, mtime_ns) IN (VALUES ",
            );
            let mut args: Vec<i64> = Vec::with_capacity(chunk.len() * 2);
            for (i, (_, id)) in chunk.iter().enumerate() {
                if i > 0 {
                    sql.push(',');
                }
                sql.push_str("(?,?)");
                args.push(id.size_bytes);
                args.push(id.mtime_ns);
            }
            sql.push(')');
            collect_candidates(&conn, &sql, args, chunk, false, &mut found)?;
        }

        // ③ 过滤：旧文件真的没了 + 新路径确实没记录，再改键
        let mut out = Vec::new();
        let mut claimed: Vec<String> = Vec::new();
        for (new_path, (old_path, rec)) in found {
            if old_path == new_path || claimed.contains(&old_path) {
                continue;
            }
            if !is_gone(&old_path) {
                continue;
            }
            if !dry_run {
                let now = crate::now_rfc3339();
                conn.execute(
                    "INSERT INTO record(path, state, source, message, updated_at, dev, ino, size_bytes, mtime_ns)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                     ON CONFLICT(path) DO UPDATE SET
                       state=excluded.state, source=excluded.source,
                       message=excluded.message, updated_at=excluded.updated_at,
                       dev=excluded.dev, ino=excluded.ino,
                       size_bytes=excluded.size_bytes, mtime_ns=excluded.mtime_ns",
                    params![
                        new_path,
                        rec.state,
                        rec.source,
                        rec.message,
                        now,
                        ids.get(&new_path).map(|i| i.dev),
                        ids.get(&new_path).map(|i| i.ino),
                        ids.get(&new_path).map(|i| i.size_bytes),
                        ids.get(&new_path).map(|i| i.mtime_ns)
                    ],
                )
                .map_err(io_err)?;
                conn.execute("DELETE FROM record WHERE path = ?1", params![old_path])
                    .map_err(io_err)?;
            }
            claimed.push(old_path.clone());
            out.push((old_path, new_path, rec));
        }
        Ok(out)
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

/// `adopt_records` 的查询助手：按 `by_inode` 选出的身份键，把命中的记录行
/// 回连到本次待认领的新路径上（`found`: 新路径 → (旧路径, 记录)）。
fn collect_candidates(
    conn: &Connection,
    sql: &str,
    args: Vec<i64>,
    chunk: &[(String, FileIdentity)],
    by_inode: bool,
    found: &mut HashMap<String, (String, Record)>,
) -> Result<()> {
    let mut want: HashMap<(i64, i64), &str> = HashMap::with_capacity(chunk.len());
    for (path, id) in chunk {
        let key = if by_inode {
            (id.dev, id.ino)
        } else {
            (id.size_bytes, id.mtime_ns)
        };
        want.insert(key, path.as_str());
    }
    let mut stmt = conn.prepare(sql).map_err(io_err)?;
    let mut rows = stmt.query(params_from_iter(args)).map_err(io_err)?;
    while let Some(r) = rows.next().map_err(io_err)? {
        let id = FileIdentity {
            dev: r.get::<_, Option<i64>>(5).map_err(io_err)?.unwrap_or(0),
            ino: r.get::<_, Option<i64>>(6).map_err(io_err)?.unwrap_or(0),
            size_bytes: r.get::<_, Option<i64>>(7).map_err(io_err)?.unwrap_or(0),
            mtime_ns: r.get::<_, Option<i64>>(8).map_err(io_err)?.unwrap_or(0),
        };
        let key = if by_inode {
            (id.dev, id.ino)
        } else {
            (id.size_bytes, id.mtime_ns)
        };
        let Some(new_path) = want.get(&key) else {
            continue;
        };
        if found.contains_key(*new_path) {
            continue;
        }
        let old_path: String = r.get(0).map_err(io_err)?;
        if old_path == *new_path {
            continue;
        }
        found.insert(
            (*new_path).to_string(),
            (
                old_path.clone(),
                Record {
                    path: old_path,
                    state: r.get(1).map_err(io_err)?,
                    source: r.get(2).map_err(io_err)?,
                    message: r.get(3).map_err(io_err)?,
                    updated_at: r.get(4).map_err(io_err)?,
                    missing: false,
                },
            ),
        );
    }
    Ok(())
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
        st.upsert_record("/a/x.flac", "ok", Some("netease"), None, None).unwrap();
        st.upsert_record("/a/y.flac", "failed", None, Some("没找到"), None).unwrap();
        st.upsert_record("/a/sub/z.flac", "ok", None, None, None).unwrap();

        let map = st.records_in_dir("/a").unwrap();
        assert_eq!(map.len(), 2, "只应返回本层");
        assert_eq!(map["/a/x.flac"].state, "ok");
        assert_eq!(map["/a/y.flac"].state, "failed");

        // 再写一次是更新而不是新增
        st.upsert_record("/a/x.flac", "skipped", None, None, None).unwrap();
        let map = st.records_in_dir("/a").unwrap();
        assert_eq!(map["/a/x.flac"].state, "skipped");
    }

    fn id(dev: i64, ino: i64, size: i64, mtime: i64) -> FileIdentity {
        FileIdentity {
            dev,
            ino,
            size_bytes: size,
            mtime_ns: mtime,
        }
    }

    #[test]
    fn adopt_records_by_identity() {
        let st = Store::open_memory().unwrap();
        st.upsert_record(
            "/inbox/a.flac",
            "ok",
            Some("netease"),
            None,
            Some(id(1, 42, 1000, 111)),
        )
        .unwrap();

        // 同盘 mv：inode 不变、旧路径消失 → 认领
        let mut ids = HashMap::new();
        ids.insert("/sorted/a.flac".to_string(), id(1, 42, 1000, 111));
        let got = st
            .adopt_records(&ids, |p| p == "/inbox/a.flac", false)
            .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "/inbox/a.flac");
        assert!(st.records_in_dir("/inbox").unwrap().is_empty(), "旧行应被删掉");
        let map = st.records_in_dir("/sorted").unwrap();
        assert_eq!(map["/sorted/a.flac"].state, "ok");
        assert_eq!(map["/sorted/a.flac"].source.as_deref(), Some("netease"));

        // 再认领一次：记录已经在 /sorted/a.flac，不会重复搬
        assert!(st.adopt_records(&ids, |_| true, false).unwrap().is_empty());
    }

    #[test]
    fn adopt_records_needs_old_file_gone() {
        let st = Store::open_memory().unwrap();
        st.upsert_record(
            "/inbox/b.flac",
            "ok",
            None,
            None,
            Some(id(1, 7, 5, 9)),
        )
        .unwrap();

        // cp -p 出来的副本：内容一致（size+mtime 相同），但 inode 不同
        let mut ids = HashMap::new();
        ids.insert("/sorted/b.flac".to_string(), id(1, 8, 5, 9));

        // 原件还在 → 不许把它的记录抢走
        assert!(st.adopt_records(&ids, |_| false, false).unwrap().is_empty());
        assert!(st.records_in_dir("/inbox").unwrap().contains_key("/inbox/b.flac"));

        // dry_run 只报告不改库
        let got = st
            .adopt_records(&ids, |p| p == "/inbox/b.flac", true)
            .unwrap();
        assert_eq!(got.len(), 1);
        assert!(st.records_in_dir("/inbox").unwrap().contains_key("/inbox/b.flac"));

        // 原件消失 → 走 (size, mtime) 兜底命中
        let got = st
            .adopt_records(&ids, |p| p == "/inbox/b.flac", false)
            .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, "/sorted/b.flac");
        assert!(st.records_in_dir("/sorted").unwrap().contains_key("/sorted/b.flac"));
    }

    #[test]
    fn records_for_crosses_directories() {
        let st = Store::open_memory().unwrap();
        st.upsert_record("/a/1.flac", "ok", None, None, None).unwrap();
        st.upsert_record("/a/b/2.flac", "failed", None, None, None).unwrap();
        st.upsert_record("/a/b/c/3.flac", "ok", None, None, None).unwrap();

        let map = st
            .records_for(&[
                "/a/1.flac".to_string(),
                "/a/b/c/3.flac".to_string(),
                "/a/missing.flac".to_string(),
            ])
            .unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map["/a/b/c/3.flac"].state, "ok");
        assert!(!map.contains_key("/a/missing.flac"));
        assert!(st.records_for(&[]).unwrap().is_empty());
    }

    #[test]
    fn record_paths_and_legacy_schema_drop() {
        let st = Store::open_memory().unwrap();
        st.upsert_record("/a/1.flac", "ok", None, None, None).unwrap();
        let known = st
            .record_paths(&["/a/1.flac".to_string(), "/a/2.flac".to_string()])
            .unwrap();
        assert!(known.contains("/a/1.flac"));
        assert!(!known.contains("/a/2.flac"));

        // 旧结构（没有身份列）的库：打开时把 record 丢掉，当作「历史的都未刮削」
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("old.db");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE record (path TEXT PRIMARY KEY, state TEXT NOT NULL,
                    source TEXT, message TEXT, updated_at TEXT NOT NULL);
                 INSERT INTO record VALUES('/a/1.flac','ok',NULL,NULL,'2024-01-01T00:00:00Z');",
            )
            .unwrap();
        }
        let st = Store::open(&db).unwrap();
        assert!(st.records_in_dir("/a").unwrap().is_empty());
    }

    #[test]
    fn rename_record_moves_row() {
        let st = Store::open_memory().unwrap();

        // 没有旧行 → 什么都不做
        st.rename_record("/a/none.flac", "/b/none.flac").unwrap();
        assert!(st.records_in_dir("/b").unwrap().is_empty());

        st.upsert_record("/a/x.flac", "ok", Some("netease"), None, None).unwrap();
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
        st.upsert_record("/a/x_1%.flac", "ok", None, None, None).unwrap();
        st.upsert_record("/a/xa1b.flac", "ok", None, None, None).unwrap();
        st.upsert_record("/a/sub/deep.flac", "ok", None, None, None).unwrap();
        st.upsert_record("/ab/other.flac", "ok", None, None, None).unwrap();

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
            st.upsert_record(&p, if i % 2 == 0 { "ok" } else { "failed" }, None, None, None)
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
