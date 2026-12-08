//! 整理文件夹（`docs/api.md` §3.18）。
//!
//! 只移动、不改名；按标签分组建目录；空值用 `unknown` 占位；
//! 冲突默认 `suffix`（**绝不覆盖**，D6）。

use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::model::TagSet;
use crate::paths::Library;
use crate::template::sanitize_component;

/// 可用于分组的字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    Title,
    Artist,
    Album,
    AlbumArtist,
    ReleaseType,
    Genre,
    Language,
    Comment,
    Year,
}

impl GroupBy {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "title" => GroupBy::Title,
            "artist" => GroupBy::Artist,
            "album" => GroupBy::Album,
            "albumartist" => GroupBy::AlbumArtist,
            "release_type" => GroupBy::ReleaseType,
            "genre" => GroupBy::Genre,
            "language" => GroupBy::Language,
            "comment" => GroupBy::Comment,
            "year" => GroupBy::Year,
            _ => return None,
        })
    }

    pub fn value(&self, tags: &TagSet) -> String {
        match self {
            GroupBy::Title => tags.title.clone().unwrap_or_default(),
            GroupBy::Artist => tags.artist.join(","),
            GroupBy::Album => tags.album.clone().unwrap_or_default(),
            GroupBy::AlbumArtist => tags.albumartist.join(","),
            GroupBy::ReleaseType => tags.release_type.clone().unwrap_or_default(),
            GroupBy::Genre => tags.genre.join(","),
            GroupBy::Language => tags.language.clone().unwrap_or_default(),
            GroupBy::Comment => tags.comment.clone().unwrap_or_default(),
            GroupBy::Year => tags.year.map(|y| y.to_string()).unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    Skip,
    Suffix,
    Fail,
}

impl Conflict {
    pub fn parse(s: &str) -> Self {
        match s {
            "skip" => Conflict::Skip,
            "fail" => Conflict::Fail,
            _ => Conflict::Suffix,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TidyRequest {
    pub paths: Vec<String>,
    pub root: String,
    pub group_by: Vec<GroupBy>,
    pub unknown: String,
    pub recursive: bool,
    pub dry_run: bool,
    pub on_conflict: Conflict,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Move {
    pub from: String,
    pub to: String,
    pub status: &'static str, // ok | conflict | skip | rolled_back
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TidyReport {
    pub dry_run: bool,
    pub moves: Vec<Move>,
    pub created_dirs: Vec<String>,
}

/// 执行整理。返回报告；冲突策略为 `fail` 时会回滚已移动的文件。
pub fn tidy(library: &Library, req: &TidyRequest) -> Result<TidyReport> {
    if req.group_by.is_empty() {
        return Err(CoreError::PathInvalid);
    }
    let root_abs = library.resolve(&req.root)?;

    // 收集文件
    let mut files: Vec<String> = Vec::new();
    for p in &req.paths {
        files.extend(crate::autotag::expand(library, p, req.recursive)?);
    }
    files.sort();
    files.dedup();

    let mut report = TidyReport {
        dry_run: req.dry_run,
        ..Default::default()
    };
    let mut created: Vec<PathBuf> = Vec::new();
    let mut done: Vec<Move> = Vec::new();

    for rel in files {
        let abs = match library.resolve_existing(&rel) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let tags = match crate::tags::read(&abs) {
            Ok(t) => t.tags,
            Err(_) => continue,
        };
        let mut dir = root_abs.clone();
        for g in &req.group_by {
            let v = g.value(&tags);
            let v = if v.trim().is_empty() {
                req.unknown.clone()
            } else {
                v
            };
            dir.push(sanitize_component(&v));
        }
        let file_name = abs
            .file_name()
            .map(|s| s.to_os_string())
            .ok_or(CoreError::PathInvalid)?;
        let mut target = dir.join(&file_name);

        if target.exists() && target != abs {
            match req.on_conflict {
                Conflict::Skip => {
                    report.moves.push(Move {
                        from: rel,
                        to: library.relative(&target),
                        status: "skip",
                    });
                    continue;
                }
                Conflict::Fail => {
                    if !req.dry_run {
                        for m in done.iter().rev() {
                            if m.status == "ok" {
                                let _ = std::fs::rename(
                                    library.resolve(&m.to).unwrap_or_default(),
                                    library.resolve(&m.from).unwrap_or_default(),
                                );
                            }
                        }
                    }
                    for m in report.moves.iter_mut().chain(done.iter_mut()) {
                        if m.status == "ok" {
                            m.status = "rolled_back";
                        }
                    }
                    report.moves.extend(done);
                    return Err(CoreError::Internal(
                        "目标文件已存在，已按 fail 策略回滚".into(),
                    ));
                }
                Conflict::Suffix => {
                    target = unique_path(&dir, &file_name.to_string_lossy());
                }
            }
        }

        if !req.dry_run {
            if !dir.exists() {
                std::fs::create_dir_all(&dir)?;
                created.push(dir.clone());
            }
            if let Err(e) = std::fs::rename(&abs, &target) {
                report.moves.push(Move {
                    from: rel,
                    to: library.relative(&target),
                    status: "skip",
                });
                tracing::warn!(from = %abs.display(), error = %e, "移动失败");
                continue;
            }
        }
        let m = Move {
            from: rel,
            to: library.relative(&target),
            status: "ok",
        };
        report.moves.push(m.clone());
        done.push(m);
    }

    report.created_dirs = created.iter().map(|d| library.relative(d)).collect();
    report.created_dirs.sort();
    report.created_dirs.dedup();
    Ok(report)
}

/// 生成 `name (2).ext` 这类不冲突的名字。
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 2..1000 {
        let candidate = dir.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_groups() {
        assert_eq!(GroupBy::parse("album"), Some(GroupBy::Album));
        assert_eq!(GroupBy::parse("albumartist"), Some(GroupBy::AlbumArtist));
        assert!(GroupBy::parse("nope").is_none());
        assert_eq!(Conflict::parse("fail"), Conflict::Fail);
        assert_eq!(Conflict::parse("whatever"), Conflict::Suffix);
    }

    #[test]
    fn group_value_falls_back_to_unknown() {
        let tags = TagSet::default();
        assert_eq!(GroupBy::Album.value(&tags), "");
        assert_eq!(GroupBy::Artist.value(&tags), "");
    }
}
