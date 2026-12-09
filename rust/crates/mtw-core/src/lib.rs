//! mtw-core：标签读写引擎、路径解析、模板、评分。
//!
//! 契约见 `docs/api.md`；关键实测结论见 §7.4 / §7.5。

pub mod error;
pub mod fs;
pub mod model;
pub mod paths;
pub mod score;
pub mod autotag;
pub mod source;
pub mod store;
pub mod tidy;
pub mod tags;
pub mod template;

pub use error::{CoreError, Result};
pub use model::*;
pub use paths::Library;
pub use store::Store;
pub use tags::{id3_block_len, read, write, ALLOW_EXT};

/// 当前时间（RFC3339 UTC，秒级）。
pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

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
