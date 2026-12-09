//! 目录浏览（`GET /fs/list`，docs/api.md §3.2）。实时扫描，不建索引。

use std::collections::HashMap;
use std::path::Path;
use std::time::SystemTime;

use crate::error::{CoreError, Result};
use crate::model::FileEntry;
use crate::paths::Library;

/// 文件的稳定身份：用来在文件被 `mv`/`rename` 后认领它的历史记录（D33）。
///
/// * `dev`+`ino`：同盘 `mv` 不变，最可靠；
/// * `size_bytes`+`mtime_ns`：跨盘 `mv`（copy+delete）会换 inode，但会保留大小与 mtime。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    pub dev: i64,
    pub ino: i64,
    pub size_bytes: i64,
    pub mtime_ns: i64,
}

impl FileIdentity {
    /// 从已有的 `metadata()` 构造（列表里本来就要 stat 一次，不用再打一次）。
    pub fn from_metadata(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev() as i64, meta.ino() as i64)
        };
        #[cfg(not(unix))]
        let (dev, ino) = (0i64, 0i64);
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        Self {
            dev,
            ino,
            size_bytes: meta.len() as i64,
            mtime_ns,
        }
    }

    /// 单独 stat 一次（写完标签后存记录时用）。
    pub fn stat(path: &Path) -> Option<Self> {
        std::fs::metadata(path).ok().map(|m| Self::from_metadata(&m))
    }

    /// 平台上是否真拿到了 inode（非 Unix 恒为 0，只能靠内容匹配）。
    pub fn has_inode(&self) -> bool {
        self.dev != 0 && self.ino != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    Name,
    Mtime,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
}

pub struct ListOptions<'a> {
    pub sort: SortBy,
    pub order: Order,
    pub query: Option<&'a str>,
    pub include_unsupported: bool,
    /// 单目录条目上限（超出置 `truncated`）
    pub limit: usize,
}

impl Default for ListOptions<'_> {
    fn default() -> Self {
        Self {
            sort: SortBy::Name,
            order: Order::Asc,
            query: None,
            include_unsupported: false,
            limit: 5000,
        }
    }
}

pub struct ListResult {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FileEntry>,
    /// 文件路径 → 身份，用于认领「被 mv 走的历史记录」（不进 JSON，仅内部用）
    pub ids: HashMap<String, FileIdentity>,
    pub dirs: usize,
    pub files: usize,
    pub bytes: u64,
    pub truncated: bool,
}

pub fn list(library: &Library, rel: &str, opts: &ListOptions) -> Result<ListResult> {
    let dir = library.resolve_existing(rel)?;
    if !dir.is_dir() {
        return Err(CoreError::PathNotDir);
    }
    let query = opts.query.map(|q| q.to_lowercase());
    let mut dirs: Vec<FileEntry> = Vec::new();
    let mut files: Vec<FileEntry> = Vec::new();
    let mut ids: HashMap<String, FileIdentity> = HashMap::new();
    let mut total_bytes = 0u64;

    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if let Some(q) = &query {
            if !name.to_lowercase().contains(q) {
                continue;
            }
        }
        let abs = entry.path();
        let is_dir = meta.is_dir();
        let ext = if is_dir {
            None
        } else {
            abs.extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
        };
        let supported = !is_dir
            && ext
                .as_deref()
                .map(|e| crate::tags::ALLOW_EXT.contains(&e))
                .unwrap_or(false);
        if !is_dir && !supported && !opts.include_unsupported {
            continue;
        }
        let item = FileEntry {
            name,
            path: library.relative(&abs),
            kind: if is_dir { "dir" } else { "file" },
            size_bytes: if is_dir { None } else { Some(meta.len()) },
            mtime: fmt_time(meta.modified().ok()),
            ext,
            supported,
            child_count: None,
            record: None,
        };
        if is_dir {
            dirs.push(item);
        } else {
            total_bytes += meta.len();
            ids.insert(item.path.clone(), FileIdentity::from_metadata(&meta));
            files.push(item);
        }
    }

    sort_entries(&mut dirs, opts);
    sort_entries(&mut files, opts);

    let truncated = dirs.len() + files.len() > opts.limit;
    let mut entries = dirs;
    let dirs_n = entries.len();
    entries.append(&mut files);
    entries.truncate(opts.limit);
    let files_n = entries.len().saturating_sub(dirs_n.min(entries.len()));

    Ok(ListResult {
        path: library.relative(&dir),
        parent: dir
            .parent()
            .filter(|p| p.starts_with(library.root()))
            .map(|p| library.relative(p)),
        entries,
        ids,
        dirs: dirs_n,
        files: files_n,
        bytes: total_bytes,
        truncated,
    })
}

fn sort_entries(entries: &mut [FileEntry], opts: &ListOptions) {
    match opts.sort {
        SortBy::Name => entries.sort_by(|a, b| natural_cmp(&a.name, &b.name)),
        SortBy::Mtime => entries.sort_by(|a, b| a.mtime.cmp(&b.mtime)),
        SortBy::Size => entries.sort_by_key(|e| e.size_bytes.unwrap_or(0)),
    }
    if opts.order == Order::Desc {
        entries.reverse();
    }
}

/// 自然排序：数字段按数值比较（避免 "10" < "9"）。
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) => {
                if x.is_ascii_digit() && y.is_ascii_digit() {
                    let xn = take_number(&mut ai);
                    let yn = take_number(&mut bi);
                    match xn.cmp(&yn) {
                        std::cmp::Ordering::Equal => continue,
                        other => return other,
                    }
                } else {
                    ai.next();
                    bi.next();
                    match x.to_lowercase().cmp(y.to_lowercase()) {
                        std::cmp::Ordering::Equal => continue,
                        other => return other,
                    }
                }
            }
        }
    }
}

fn take_number(it: &mut std::iter::Peekable<std::str::Chars>) -> u64 {
    let mut n: u64 = 0;
    while let Some(c) = it.peek().copied() {
        if c.is_ascii_digit() {
            n = n.saturating_mul(10).saturating_add(c as u64 - '0' as u64);
            it.next();
        } else {
            break;
        }
    }
    n
}

/// 供其它模块复用：SystemTime → RFC3339 UTC 字符串。
pub(crate) fn fmt_time(t: Option<SystemTime>) -> String {
    let Some(t) = t else {
        return String::new();
    };
    let secs = t
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 只做简单的 RFC3339（UTC）
    let (y, m, d, hh, mm, ss) = civil(secs);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// 秒 → 年月日时分秒（UTC，Howard Hinnant 的算法）。
fn civil(secs: u64) -> (i64, u32, u32, u64, u64, u64) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, rem / 3600, (rem % 3600) / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v: Vec<&str> = vec!["10.flac", "9.flac", "a2.flac", "a10.flac", "a1.flac"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["9.flac", "10.flac", "a1.flac", "a2.flac", "a10.flac"]);
    }

    #[test]
    fn time_format() {
        assert_eq!(fmt_time(Some(SystemTime::UNIX_EPOCH)), "1970-01-01T00:00:00Z");
    }
}
