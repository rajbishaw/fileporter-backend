//! File and folder names that are safe on every system.
//!
//! Windows refuses (or, through `\\?\` paths, creates but then can't open or
//! delete) names that are a device name (`CON`, `PRN`, `AUX`, `NUL`,
//! `COM1`–`COM9`, `LPT1`–`LPT9`, with any extension: `aux.txt` too), that end
//! in a dot or a space, or that hold `< > : " / \ | ? *` or control
//! characters. FilePorter applies the same rules on every system, since
//! files may later be copied to Windows.

/// Characters no name component may hold (besides control characters).
pub const FORBIDDEN: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

const DEVICES: &[&str] = &["CON", "PRN", "AUX", "NUL"];

/// Whether `c` can't appear in a name.
pub fn is_forbidden_char(c: char) -> bool {
    FORBIDDEN.contains(&c) || c.is_control()
}

/// Whether `name` is a Windows device name, with or without an extension
/// (`con`, `Aux.txt`, `COM1.tar.gz`, `lpt9 .log`), case-insensitively.
pub fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    if DEVICES.iter().any(|d| stem.eq_ignore_ascii_case(d)) {
        return true;
    }
    let mut chars = stem.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let digit: Vec<char> = chars.collect();
    (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
        && matches!(digit.as_slice(), ['1'..='9' | '¹' | '²' | '³'])
}

/// What's wrong with `name` as one file or folder name, as a sentence for
/// the user; `None` when it's fine.
pub fn problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name == "." || name == ".." {
        return Some("A name can't be empty, “.” or “..”.");
    }
    if name.chars().any(is_forbidden_char) {
        return Some("A name can't contain / \\ : * ? \" < > | or control characters.");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Some("A name can't end with a dot or a space.");
    }
    if is_reserved(name) {
        return Some(
            "CON, PRN, AUX, NUL, COM1–COM9 and LPT1–LPT9 are reserved by Windows and can't be used as names, even with an extension.",
        );
    }
    None
}

/// `name` made safe as one file or folder name: forbidden and control
/// characters become `_`, trailing dots and spaces go, and a device name
/// gets `_` after its stem (`CON` → `CON_`, `aux.txt` → `aux_.txt`). An
/// empty result (or `.` / `..`) becomes `_`. Safe names come back as they
/// are.
pub fn sanitize(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if is_forbidden_char(c) { '_' } else { c })
        .collect();
    let kept = out.trim_end_matches(['.', ' ']).len();
    out.truncate(kept);
    if out.is_empty() || out == "." || out == ".." {
        return "_".into();
    }
    if is_reserved(&out) {
        let stem_end = out.find('.').unwrap_or(out.len());
        let stem = out[..stem_end].trim_end_matches(' ');
        out = format!("{stem}_{}", &out[stem_end..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_names() {
        for n in [
            "CON",
            "con",
            "Prn",
            "aux",
            "NUL",
            "nul.txt",
            "COM1",
            "com9.log",
            "LPT1",
            "lpt9",
            "aux.tar.gz",
            "CON .txt",
            "COM²",
        ] {
            assert!(is_reserved(n), "{n}");
            assert!(problem(n).is_some(), "{n}");
        }
        for n in [
            "CONSOLE", "con1", "COM0", "COM10", "LPT", "nul_", "aux_.txt", "xcon", "a.con", "",
        ] {
            assert!(!is_reserved(n), "{n}");
        }
    }

    #[test]
    fn problems() {
        assert_eq!(problem("Photos 2026"), None);
        assert_eq!(problem(".hidden"), None);
        for bad in [
            "", ".", "..", "a/b", "a\\b", "a:b", "a*", "a?", "\"a\"", "<a>", "a|b",
        ] {
            assert!(problem(bad).is_some(), "{bad}");
        }
        assert!(problem("a\u{7}b").is_some());
        assert!(problem("name.").unwrap().contains("dot"));
        assert!(problem("name ").unwrap().contains("space"));
    }

    #[test]
    fn sanitized() {
        let cases = [
            ("CON", "CON_"),
            ("con", "con_"),
            ("aux.txt", "aux_.txt"),
            ("AUX.tar.gz", "AUX_.tar.gz"),
            ("CON .txt", "CON_.txt"),
            ("lpt1", "lpt1_"),
            ("nul.", "nul_"),
            ("report.", "report"),
            ("report. . ", "report"),
            ("a:b*c?.txt", "a_b_c_.txt"),
            ("tab\there", "tab_here"),
            ("...", "_"),
            ("", "_"),
            ("..", "_"),
            ("Résumé.pdf", "Résumé.pdf"),
            ("COM10", "COM10"),
        ];
        for (raw, want) in cases {
            let got = sanitize(raw);
            assert_eq!(got, want, "{raw:?}");
            assert_eq!(problem(&got), None, "{raw:?} -> {got:?}");
            assert_eq!(sanitize(&got), got, "stable");
        }
    }
}
