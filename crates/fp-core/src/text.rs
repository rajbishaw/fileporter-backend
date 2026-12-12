//! Text helpers shared by search and sorting.

use unicode_normalization::UnicodeNormalization;

/// Key used for case-insensitive search and sorting of file names: Unicode
/// NFC (so macOS's decomposed "é" matches a typed "é") then lowercase.
pub fn name_key(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

#[cfg(test)]
mod tests {
    #[test]
    fn nfd_and_nfc_give_the_same_key() {
        let nfd = "Re\u{301}sume\u{301}.PDF";
        let nfc = "Résumé.pdf";
        assert_eq!(super::name_key(nfd), super::name_key(nfc));
    }
}
