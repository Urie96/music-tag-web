//! 统一错误类型与 HTTP 映射（错误码表见 `docs/api.md` §6）。

/// 把错误链拼成一行：`failed to parse Mpeg file: failed to parse Id3v2 tag: ...`。
///
/// thiserror 的 `Display` 只给最外层那句话，排查时看不见真正原因
/// （`failed to parse Mpeg file` 背后可能是某个 ID3v2 帧内容过短）。
pub fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        let text = s.to_string();
        if !text.is_empty() {
            out.push_str(": ");
            out.push_str(&text);
        }
        src = s.source();
    }
    out
}


pub use crate::model::{ErrorBody, ErrorDetail};

impl ErrorBody {
    pub fn of(e: &CoreError, path: Option<String>) -> Self {
        Self {
            error: ErrorDetail {
                code: e.code().1.to_string(),
                message: e.to_string(),
                path,
            },
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("路径不存在")]
    PathNotFound,
    #[error("路径非法")]
    PathInvalid,
    #[error("期望目录")]
    PathNotDir,
    #[error("权限不足")]
    PermissionDenied,
    #[error("格式不支持")]
    UnsupportedFormat,
    #[error("无封面")]
    CoverNotFound,
    #[error("无歌词")]
    LyricNotFound,
    #[error("该音源不支持歌词")]
    LyricUnsupported,
    #[error("音源请求失败: {0}")]
    SourceError(String),
    #[error("所有音源均失败")]
    AllSourcesFailed,
    #[error("作业不存在")]
    JobNotFound,
    #[error("作业已结束，无法取消")]
    JobFinished,
    #[error("fpcalc 不可用")]
    FingerprintUnavailable,
    #[error("图片无法解码")]
    ImageInvalid,
    #[error("读取标签失败: {0}")]
    TagRead(String),
    #[error("写入标签失败: {0}")]
    TagWrite(String),
    #[error("目标文件名已存在")]
    RenameConflict,
    #[error("磁盘空间不足")]
    NoSpace,
    #[error("Range 请求无法满足")]
    RangeNotSatisfiable,
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("内部错误: {0}")]
    Internal(String),
}

impl CoreError {
    /// (HTTP 状态码, 稳定错误码)
    pub fn code(&self) -> (u16, &'static str) {
        use CoreError::*;
        match self {
            PathNotFound => (404, "PATH_NOT_FOUND"),
            PathInvalid => (400, "PATH_INVALID"),
            PathNotDir => (403, "PATH_NOT_DIR"),
            PermissionDenied => (403, "PERMISSION_DENIED"),
            UnsupportedFormat => (415, "UNSUPPORTED_FORMAT"),
            CoverNotFound => (404, "COVER_NOT_FOUND"),
            LyricNotFound => (404, "LYRIC_NOT_FOUND"),
            LyricUnsupported => (400, "LYRIC_UNSUPPORTED"),
            SourceError(_) => (502, "SOURCE_UNAVAILABLE"),
            AllSourcesFailed => (502, "ALL_SOURCES_FAILED"),
            JobNotFound => (404, "JOB_NOT_FOUND"),
            JobFinished => (409, "JOB_FINISHED"),
            FingerprintUnavailable => (503, "FINGERPRINT_UNAVAILABLE"),
            ImageInvalid => (415, "IMAGE_INVALID"),
            TagRead(_) => (422, "TAG_READ_FAILED"),
            TagWrite(_) => (422, "TAG_WRITE_FAILED"),
            RenameConflict => (409, "RENAME_CONFLICT"),
            NoSpace => (507, "NO_SPACE"),
            RangeNotSatisfiable => (416, "RANGE_NOT_SATISFIABLE"),
            Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                (403, "PERMISSION_DENIED")
            }
            Io(e) if e.kind() == std::io::ErrorKind::NotFound => (404, "PATH_NOT_FOUND"),
            Io(_) => (500, "INTERNAL"),
            Internal(_) => (500, "INTERNAL"),
        }
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;
