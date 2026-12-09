//! 匹配与打分（docs/api.md §5）。繁简归一通过 `zhconv` 完成。

use crate::source::{Candidate, Query};

/// 归一化：小写、去空白、转简体。
fn normalize(s: &str) -> String {
    let lower = s.to_lowercase();
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    zhconv::zhconv(&compact, zhconv::Variant::ZhHans)
}

/// 单字段相似度：相等=2、包含=1、否则 0。
pub fn score(a: &str, b: &str) -> i32 {
    let (a, b) = (normalize(a), normalize(b));
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    if a == b {
        2
    } else if a.contains(&b) || b.contains(&a) {
        1
    } else {
        0
    }
}

/// 多值字段：取最好的两个分别计分后相加。
pub fn score_multi(query: &str, candidates: &[String]) -> i32 {
    if candidates.is_empty() {
        return 0;
    }
    if candidates.len() == 1 {
        return score(query, &candidates[0]);
    }
    let mut scores: Vec<i32> = candidates.iter().map(|c| score(query, c)).collect();
    scores.sort_unstable_by(|a, b| b.cmp(a));
    scores.iter().take(2).sum()
}

/// 时长罚分（§5.2）。
///
/// 平台给的时长通常只精确到秒，再加上前奏/静音尾巴的剪辑差，几秒内的差异是噪声；
/// 差得越多越可能是「同名不同曲」（实测同标题候选里混着 91s 的片段和 230s 的完整版）。
/// 任一侧没有时长就不扣分 —— 没有证据不等于错。
pub fn duration_penalty(query_ms: Option<u64>, cand_ms: Option<u64>) -> i32 {
    let (Some(q), Some(c)) = (query_ms, cand_ms) else {
        return 0;
    };
    if q == 0 || c == 0 {
        return 0;
    }
    match q.abs_diff(c) / 1000 {
        0..=2 => 0,
        3..=5 => -1,
        6..=15 => -2,
        _ => -3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMode {
    /// 严格：总分 >= 3 且标题必须完全匹配
    Strict,
    /// 宽松：标题完全匹配即可
    Loose,
}

/// 候选总分（§5.2）= 标题 + 歌手 + 专辑 + 时长罚分。
pub fn total_score(query: &Query, cand: &Candidate) -> i32 {
    let q_title = query.title.as_str();
    let q_artist = query.artist.as_deref();
    let mut title = score(q_title, &cand.title);
    let artist = match q_artist.filter(|s| !s.trim().is_empty()) {
        Some(a) => score_multi(a, &cand.artist),
        None => score_multi(q_title, &cand.artist),
    };
    let album = score(
        query
            .album
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(q_title),
        &cand.album,
    );

    let mut artist_score = artist;
    // 有歌手但歌手完全不匹配 → 强惩罚
    if q_artist.map(|a| !a.trim().is_empty()).unwrap_or(false) && artist_score == 0 {
        artist_score = -2;
    }
    // 没有歌手字段时，标题里可能混着歌手名
    if q_artist.map(|a| a.trim().is_empty()).unwrap_or(true) && artist_score >= 1 && title >= 1 {
        title = 2;
    }
    title + artist_score + album + duration_penalty(query.duration_ms, cand.duration_ms)
}

/// 判定是否采纳（§5.3）。
pub fn accept(mode: MatchMode, title_score: i32, total: i32) -> bool {
    match mode {
        MatchMode::Strict => total >= 3 && title_score >= 2,
        MatchMode::Loose => title_score == 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_partial() {
        assert_eq!(score("稻香", "稻香"), 2);
        assert_eq!(score("稻香 (Live)", "稻香"), 1);
        assert_eq!(score("稻香", "晴天"), 0);
    }

    #[test]
    fn space_and_case_insensitive() {
        assert_eq!(score("Hello World", "helloworld"), 2);
    }

    #[test]
    fn traditional_to_simplified() {
        assert_eq!(score("稻香", "稻香"), 2);
        // 「週杰倫」→「周杰伦」
        assert_eq!(score("周杰伦", "週杰倫"), 2);
    }

    #[test]
    fn artist_penalty() {
        let t = total_score(&q("稻香", Some("周杰伦"), Some("魔杰座"), None), &c("稻香", &["五月天"], "魔杰座", None));
        assert!(t < 3, "歌手不匹配应被惩罚，实际 {t}");
    }

    #[test]
    fn strict_requires_exact_title() {
        assert!(!accept(MatchMode::Strict, 1, 5));
        assert!(accept(MatchMode::Strict, 2, 3));
        assert!(accept(MatchMode::Loose, 2, 0));
    }

    #[test]
    fn duration_penalty_ladder() {
        // 2s 内是取整噪声，不扣分
        assert_eq!(duration_penalty(Some(229_000), Some(230_266)), 0);
        assert_eq!(duration_penalty(Some(229_000), Some(232_000)), -1);
        assert_eq!(duration_penalty(Some(229_000), Some(240_000)), -2);
        assert_eq!(duration_penalty(Some(229_000), Some(245_000)), -3);
        // 任一侧缺时长/为 0 → 不扣分
        assert_eq!(duration_penalty(None, Some(230_000)), 0);
        assert_eq!(duration_penalty(Some(0), Some(230_000)), 0);
    }

    /// 同名同歌手不同版本：时长能拉开分差，且长得离谱的被 strict 拦掉
    #[test]
    fn duration_separates_versions() {
        let query = q("She", Some("Groove Coverage"), None, Some(229_000));
        let full = c("She", &["Groove Coverage"], "", Some(230_000));
        let clip = c("She", &["Groove Coverage"], "", Some(91_000));

        assert_eq!(total_score(&query, &full), 4);
        assert_eq!(total_score(&query, &clip), 1);
        assert!(!accept(MatchMode::Strict, 2, total_score(&query, &clip)));
    }

    fn q(title: &str, artist: Option<&str>, album: Option<&str>, duration_ms: Option<u64>) -> Query {
        Query {
            title: title.to_string(),
            artist: artist.map(str::to_string),
            album: album.map(str::to_string),
            duration_ms,
        }
    }

    fn c(title: &str, artists: &[&str], album: &str, duration_ms: Option<u64>) -> Candidate {
        let mut cand = Candidate::new(crate::source::Source::Netease, "1");
        cand.title = title.to_string();
        cand.artist = artists.iter().map(|s| s.to_string()).collect();
        cand.album = album.to_string();
        cand.duration_ms = duration_ms;
        cand
    }
}
