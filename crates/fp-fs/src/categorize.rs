//! Basic categorisation by extension (P0). Content sniffing and AI
//! classification are P1.

use std::collections::HashMap;

use fp_core::dto::{CategoryExtensions, FileKind};

/// Category for a file extension (case-insensitive, without the dot).
pub fn kind_for_extension(ext: Option<&str>) -> FileKind {
    let Some(ext) = ext else {
        return FileKind::Other;
    };
    let ext = ext.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "pages" | "ppt" | "pptx"
        | "odp" | "key" | "xls" | "xlsx" | "ods" | "numbers" | "csv" | "tsv" | "epub" | "tex" => {
            FileKind::Document
        }
        "jpg" | "jpeg" | "png" | "gif" | "heic" | "heif" | "webp" | "bmp" | "tif" | "tiff"
        | "svg" | "ico" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" | "psd" | "ai" => {
            FileKind::Image
        }
        "mp4" | "mov" | "mkv" | "avi" | "wmv" | "webm" | "m4v" | "flv" | "mpg" | "mpeg" | "3gp" => {
            FileKind::Video
        }
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "opus" | "aiff" | "aif" | "wma"
        | "mid" | "midi" => FileKind::Audio,
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "dmg" | "iso"
        | "pkg" | "msi" | "exe" | "cab" => FileKind::Archive,
        "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "py" | "rs" | "go" | "java" | "kt"
        | "swift" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "rb" | "php" | "sh" | "bash"
        | "zsh" | "ps1" | "bat" | "json" | "yaml" | "yml" | "toml" | "xml" | "html" | "htm"
        | "css" | "scss" | "sql" | "ipynb" => FileKind::Code,
        _ => FileKind::Other,
    }
}

/// Extension → kind: the user's overrides (Settings `categoryExtensions`)
/// first, then the built-in table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Classifier {
    overrides: HashMap<String, FileKind>,
}

impl Classifier {
    /// Build from overrides already checked by [`normalize_overrides`].
    pub fn new(overrides: &CategoryExtensions) -> Self {
        let overrides = overrides
            .iter()
            .flat_map(|(kind, exts)| exts.iter().map(move |e| (e.to_ascii_lowercase(), *kind)))
            .collect();
        Self { overrides }
    }

    pub fn kind(&self, ext: Option<&str>) -> FileKind {
        if let Some(e) = ext {
            if let Some(k) = self.overrides.get(&e.to_ascii_lowercase()) {
                return *k;
            }
        }
        kind_for_extension(ext)
    }
}

/// Tidy override lists (trim, drop the dot, lowercase, sort, dedupe) and
/// refuse bad ones. `Err((extension, message))` names the first problem.
pub fn normalize_overrides(
    map: &CategoryExtensions,
) -> Result<CategoryExtensions, (String, &'static str)> {
    let mut owner: HashMap<String, FileKind> = HashMap::new();
    let mut out = CategoryExtensions::new();
    for (kind, exts) in map {
        let mut list = Vec::new();
        for raw in exts {
            let e = raw.trim().trim_start_matches('.').to_lowercase();
            if e.is_empty()
                || e.len() > 32
                || e.chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '.' | '/' | '\\'))
            {
                return Err((
                    raw.clone(),
                    "Extensions are a short word without dots or spaces, like “log”.",
                ));
            }
            match owner.get(&e) {
                Some(k) if k != kind => {
                    return Err((e, "An extension can only belong to one category."))
                }
                Some(_) => continue,
                None => {
                    owner.insert(e.clone(), *kind);
                    list.push(e);
                }
            }
        }
        list.sort();
        if !list.is_empty() {
            out.insert(*kind, list);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_win_and_are_validated() {
        let mut m = CategoryExtensions::new();
        m.insert(
            FileKind::Code,
            vec![" .LOG".into(), "log".into(), "pdf".into()],
        );
        let n = normalize_overrides(&m).unwrap();
        assert_eq!(n[&FileKind::Code], vec!["log", "pdf"]);
        let c = Classifier::new(&n);
        assert_eq!(c.kind(Some("LOG")), FileKind::Code);
        assert_eq!(c.kind(Some("pdf")), FileKind::Code, "moved from documents");
        assert_eq!(c.kind(Some("png")), FileKind::Image, "built-in otherwise");
        assert_eq!(c.kind(None), FileKind::Other);
        assert_eq!(Classifier::default().kind(Some("pdf")), FileKind::Document);

        m.insert(FileKind::Document, vec!["log".into()]);
        assert_eq!(normalize_overrides(&m).unwrap_err().0, "log");
        let mut bad = CategoryExtensions::new();
        bad.insert(FileKind::Other, vec!["tar.gz".into()]);
        assert!(normalize_overrides(&bad).is_err());
        bad.insert(FileKind::Other, vec!["  ".into()]);
        assert!(normalize_overrides(&bad).is_err());
    }

    #[test]
    fn matches_prototype_categories() {
        assert_eq!(kind_for_extension(Some("PPTX")), FileKind::Document);
        assert_eq!(kind_for_extension(Some("heic")), FileKind::Image);
        assert_eq!(kind_for_extension(Some("mov")), FileKind::Video);
        assert_eq!(kind_for_extension(Some("m4a")), FileKind::Audio);
        assert_eq!(kind_for_extension(Some("dmg")), FileKind::Archive);
        assert_eq!(kind_for_extension(Some("json")), FileKind::Code);
        assert_eq!(kind_for_extension(Some("xyz")), FileKind::Other);
        assert_eq!(kind_for_extension(None), FileKind::Other);
    }
}
