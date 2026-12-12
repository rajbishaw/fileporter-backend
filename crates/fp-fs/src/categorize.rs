//! Basic categorisation by extension (P0). Content sniffing and AI
//! classification are P1.

use fp_core::dto::FileKind;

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

#[cfg(test)]
mod tests {
    use super::*;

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
