//! 路径解析：对外一律相对 `library_root`，响应里绝不出现宿主机绝对路径（D2/D17）。

use std::path::{Component, Path, PathBuf};

use crate::error::{CoreError, Result};

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
    label: String,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>, label: impl Into<String>) -> Result<Self> {
        let root = root.into();
        let root = root.canonicalize().map_err(|_| CoreError::PathNotFound)?;
        if !root.is_dir() {
            return Err(CoreError::PathNotDir);
        }
        Ok(Self {
            root,
            label: label.into(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// 把 API 传进来的 `path` 解析为真实路径，并保证不逃逸出 `library_root`。
    pub fn resolve(&self, rel: &str) -> Result<PathBuf> {
        let rel = rel.trim();
        if rel.contains('\0') {
            return Err(CoreError::PathInvalid);
        }
        let mut out = self.root.clone();
        for comp in Path::new(rel).components() {
            match comp {
                Component::RootDir | Component::Prefix(_) => {} // 前导 "/" 视为相对 root
                Component::CurDir => {}
                Component::ParentDir => return Err(CoreError::PathInvalid),
                Component::Normal(part) => out.push(part),
            }
        }
        // 防符号链接逃逸：对已存在的路径做 canonicalize 再比对
        if let Ok(real) = out.canonicalize() {
            if !real.starts_with(&self.root) {
                return Err(CoreError::PathInvalid);
            }
            return Ok(real);
        }
        if !out.starts_with(&self.root) {
            return Err(CoreError::PathInvalid);
        }
        Ok(out)
    }

    /// 解析为已存在的路径，不存在则 404。
    pub fn resolve_existing(&self, rel: &str) -> Result<PathBuf> {
        let p = self.resolve(rel)?;
        if !p.exists() {
            return Err(CoreError::PathNotFound);
        }
        Ok(p)
    }

    /// 真实路径 → 对外展示用的相对路径（永远以 `/` 开头）。
    pub fn relative(&self, abs: &Path) -> String {
        let rel = abs.strip_prefix(&self.root).unwrap_or(abs);
        let s = rel.to_string_lossy().replace('\\', "/");
        if s.is_empty() {
            "/".to_string()
        } else {
            format!("/{s}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        let library = Library::new(dir.path(), "曲库").unwrap();
        (dir, library)
    }

    #[test]
    fn resolves_relative() {
        let (_d, l) = lib();
        assert_eq!(l.relative(&l.resolve("/a/b").unwrap()), "/a/b");
        assert_eq!(l.relative(&l.resolve("a/b").unwrap()), "/a/b");
    }

    #[test]
    fn rejects_escape() {
        let (_d, l) = lib();
        assert!(matches!(l.resolve("../etc"), Err(CoreError::PathInvalid)));
        assert!(matches!(l.resolve("/a/../../etc"), Err(CoreError::PathInvalid)));
    }

    #[test]
    fn missing_is_404() {
        let (_d, l) = lib();
        assert!(matches!(
            l.resolve_existing("/nope"),
            Err(CoreError::PathNotFound)
        ));
    }
}
