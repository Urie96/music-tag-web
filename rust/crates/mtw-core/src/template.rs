//! 变量模板：只支持 `${name}` 单层替换，未定义变量→空串（docs/api.md §4）。

use std::path::Path;

use crate::model::TagSet;

/// 模板可用的变量集合。
pub struct Vars {
    pub title: String,
    pub artist: String,
    pub albumartist: String,
    pub album: String,
    pub genre: String,
    pub year: String,
    pub tracknumber: String,
    pub discnumber: String,
    pub filename: String,
    pub ext: String,
}

impl Vars {
    pub fn from_tags(tags: &TagSet, path: &Path) -> Self {
        Self {
            title: tags.title.clone().unwrap_or_default(),
            artist: tags.artist.join(","),
            albumartist: tags.albumartist.join(","),
            album: tags.album.clone().unwrap_or_default(),
            genre: tags.genre.join(","),
            year: tags.year.map(|y| y.to_string()).unwrap_or_default(),
            tracknumber: tags.track_number.map(|n| n.to_string()).unwrap_or_default(),
            discnumber: tags.disc_number.map(|n| n.to_string()).unwrap_or_default(),
            filename: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ext: path
                .extension()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        Some(match name {
            "title" => &self.title,
            "artist" => &self.artist,
            "albumartist" => &self.albumartist,
            "album" => &self.album,
            "genre" => &self.genre,
            "year" => &self.year,
            "tracknumber" => &self.tracknumber,
            "discnumber" => &self.discnumber,
            "filename" => &self.filename,
            "ext" => &self.ext,
            _ => return None,
        })
        .map(|s| s.as_str())
    }
}

/// 渲染模板，未定义变量替换为空串。
pub fn render(template: &str, vars: &Vars) -> String {
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            if let Some(close) = template[i + 2..].find('}') {
                let name = &template[i + 2..i + 2 + close];
                out.push_str(vars.get(name).unwrap_or(""));
                i = i + 2 + close + 1;
                continue;
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 渲染文件名模板并清洗非法字符（路径分隔符、控制字符）。
pub fn render_filename(template: &str, vars: &Vars) -> String {
    let rendered = render(template, vars);
    sanitize_component(&rendered)
}

/// 清洗单个路径组件。
pub fn sanitize_component(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim().to_string();
    // 255 字节上限，按字符边界截断
    if trimmed.len() <= 255 {
        return trimmed;
    }
    let mut end = 255;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vars {
        Vars {
            title: "稻香".into(),
            artist: "周杰伦".into(),
            albumartist: "周杰伦".into(),
            album: "魔杰座".into(),
            genre: "Pop".into(),
            year: "2008".into(),
            tracknumber: "1".into(),
            discnumber: "1".into(),
            filename: "track01".into(),
            ext: "flac".into(),
        }
    }

    #[test]
    fn simple() {
        assert_eq!(
            render("${artist}/${album}/${tracknumber}. ${title}", &vars()),
            "周杰伦/魔杰座/1. 稻香"
        );
    }

    #[test]
    fn unknown_var_becomes_empty() {
        assert_eq!(render("a${nope}b", &vars()), "ab");
    }

    #[test]
    fn unterminated() {
        assert_eq!(render("a${title", &vars()), "a${title");
    }

    #[test]
    fn filename_sanitized() {
        assert_eq!(render_filename("${artist}/${album}", &vars()), "周杰伦_魔杰座");
    }
}
