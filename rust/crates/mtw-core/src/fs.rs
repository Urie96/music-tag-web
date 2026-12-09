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
    /// 递归平铺：把子目录里的文件全铺到一层（目录本身不返回），便于按状态批量刮削
    pub recursive: bool,
    /// 单目录（递归时是整棵子树）条目上限（超出置 `truncated`）
    pub limit: usize,
}

impl Default for ListOptions<'_> {
    fn default() -> Self {
        Self {
            sort: SortBy::Name,
            order: Order::Asc,
            query: None,
            include_unsupported: false,
            recursive: false,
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
    if opts.recursive {
        return list_flat(library, &dir, opts);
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

/// 递归平铺：把 `dir` 下所有子目录里的音频文件铺到一层。
///
/// 目录本身不进结果（平铺的意义就是「不关心在哪个子文件夹」）；`q` 仍然只匹配文件名，
/// `summary.dirs` 是扫描到的子目录数。超过 `limit` 就截断并置 `truncated`。
fn list_flat(library: &Library, dir: &Path, opts: &ListOptions) -> Result<ListResult> {
    let query = opts.query.map(|q| q.to_lowercase());
    let mut files: Vec<FileEntry> = Vec::new();
    let mut ids: HashMap<String, FileIdentity> = HashMap::new();
    let mut total_bytes = 0u64;
    let mut dirs_seen = 0usize;
    let mut truncated = false;

    let mut stack = vec![dir.to_path_buf()];
    'walk: while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current)? {
            let entry = entry?;
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let abs = entry.path();
            if meta.is_dir() {
                dirs_seen += 1;
                stack.push(abs);
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(q) = &query {
                if !name.to_lowercase().contains(q) {
                    continue;
                }
            }
            let ext = abs
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase());
            let supported = ext
                .as_deref()
                .map(|e| crate::tags::ALLOW_EXT.contains(&e))
                .unwrap_or(false);
            if !supported && !opts.include_unsupported {
                continue;
            }
            let item = FileEntry {
                name,
                path: library.relative(&abs),
                kind: "file",
                size_bytes: Some(meta.len()),
                mtime: fmt_time(meta.modified().ok()),
                ext,
                supported,
                child_count: None,
                record: None,
            };
            total_bytes += meta.len();
            ids.insert(item.path.clone(), FileIdentity::from_metadata(&meta));
            files.push(item);
            if files.len() > opts.limit {
                truncated = true;
                break 'walk;
            }
        }
    }

    sort_entries(&mut files, opts);
    let files_n = files.len().min(opts.limit);
    files.truncate(opts.limit);

    Ok(ListResult {
        path: library.relative(dir),
        parent: dir
            .parent()
            .filter(|p| p.starts_with(library.root()))
            .map(|p| library.relative(p)),
        entries: files,
        ids,
        dirs: dirs_seen,
        files: files_n,
        bytes: total_bytes,
        truncated,
    })
}

/// 单个删除结果（`POST /fs/delete`，§3.21）。
#[derive(Debug, Clone)]
pub struct DeleteOutcome {
    pub path: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 从曲库里删文件。
///
/// * 只删**文件**：目录一律拒绝（递归删目录太危险，需要时让用户自己 ssh 处理）；
/// * 路径必须在曲库内（`Library::resolve_existing` 已经拦掉 `..` 与符号链接逃逸）；
/// * 一条失败不影响其它条目，逐条返回结果；`dry_run` 只做校验。
pub fn delete_many(library: &Library, paths: &[String], dry_run: bool) -> Vec<DeleteOutcome> {
    let mut out = Vec::with_capacity(paths.len());
    for rel in paths {
        let abs = match library.resolve_existing(rel) {
            Ok(p) => p,
            Err(e) => {
                out.push(DeleteOutcome {
                    path: rel.clone(),
                    ok: false,
                    error: Some(e.to_string()),
                });
                continue;
            }
        };
        if abs.is_dir() {
            out.push(DeleteOutcome {
                path: rel.clone(),
                ok: false,
                error: Some("只支持删除文件，不支持删除目录".into()),
            });
            continue;
        }
        if dry_run {
            out.push(DeleteOutcome {
                path: rel.clone(),
                ok: true,
                error: None,
            });
            continue;
        }
        match std::fs::remove_file(&abs) {
            Ok(()) => out.push(DeleteOutcome {
                path: rel.clone(),
                ok: true,
                error: None,
            }),
            Err(e) => out.push(DeleteOutcome {
                path: rel.clone(),
                ok: false,
                error: Some(format!("删除失败: {e}")),
            }),
        }
    }
    out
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

    fn tmp_lib(files: &[&str]) -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        for rel in files {
            let p = dir.path().join(rel.trim_start_matches('/'));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        }
        let lib = Library::new(dir.path().to_path_buf(), "测试库".to_string()).unwrap();
        (dir, lib)
    }

    #[test]
    fn delete_only_files_and_never_dirs() {
        let (d, lib) = tmp_lib(&["/a.flac", "/sub/b.flac"]);
        let out = delete_many(
            &lib,
            &[
                "/a.flac".into(),
                "/sub".into(),
                "/missing.flac".into(),
            ],
            true,
        );
        assert_eq!(out.len(), 3);
        assert!(out[0].ok, "dry_run 下存在即通过");
        assert!(!out[1].ok, "目录必须拒绝");
        assert!(!out[2].ok, "不存在的路径要报错");
        assert!(d.path().join("a.flac").exists(), "dry_run 不落盘");

        let out = delete_many(&lib, &["/a.flac".into(), "/sub/b.flac".into()], false);
        assert!(out.iter().all(|o| o.ok), "{out:?}");
        assert!(!d.path().join("a.flac").exists());
        assert!(!d.path().join("sub/b.flac").exists());
        assert!(d.path().join("sub").is_dir(), "目录本身还在");
    }

    #[test]
    fn recursive_flat_lists_nested_files_only() {
        let (_d, lib) = tmp_lib(&[
            "/a.flac",
            "/sub/b.flac",
            "/sub/deep/c.mp3",
            "/sub/deep/cover.jpg",
            "/other/t.txt",
        ]);

        let flat = list(
            &lib,
            "/",
            &ListOptions {
                recursive: true,
                ..Default::default()
            },
        )
        .unwrap();
        let names: Vec<&str> = flat.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["a.flac", "b.flac", "c.mp3"], "只平铺音频文件，不含目录");
        assert!(flat.entries.iter().all(|e| e.kind == "file"));
        assert_eq!(flat.dirs, 3, "扫描到的子目录数");
        assert_eq!(flat.ids.len(), 3, "身份要跟着平铺结果一起给出");
        assert!(!flat.truncated);

        // 非递归时只看到本层
        let plain = list(&lib, "/", &ListOptions::default()).unwrap();
        assert_eq!(plain.entries.len(), 3, "a.flac + sub/ + other/");
    }

    #[test]
    fn recursive_flat_respects_limit_and_query() {
        let (_d, lib) = tmp_lib(&["/a/1.flac", "/a/2.flac", "/a/3.flac"]);
        let out = list(
            &lib,
            "/a",
            &ListOptions {
                recursive: true,
                limit: 2,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(out.entries.len(), 2);
        assert!(out.truncated, "超出上限要置 truncated");

        let q = list(
            &lib,
            "/a",
            &ListOptions {
                recursive: true,
                query: Some("2"),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(q.entries.len(), 1);
        assert_eq!(q.entries[0].name, "2.flac");
    }
}
