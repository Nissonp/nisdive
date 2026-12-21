/// True when `needle` occurs in `haystack` with non-alphanumeric boundaries.
///
/// Matching is ASCII case-insensitive. "citi" does not match "citation",
/// and "pay" does not match "payment".
pub fn contains_bounded(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let hay = haystack.to_ascii_lowercase();
    let needle = needle.to_ascii_lowercase();
    let hay_b = hay.as_bytes();
    let ned = needle.as_bytes();
    if ned.len() > hay_b.len() {
        return false;
    }
    let mut i = 0;
    while i + ned.len() <= hay_b.len() {
        if &hay_b[i..i + ned.len()] == ned {
            let before_ok = i == 0 || !is_token_char(hay_b[i - 1]);
            let after = i + ned.len();
            let after_ok = after == hay_b.len() || !is_token_char(hay_b[after]);
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

pub fn bounded_label(value: &str, max_chars: usize) -> bool {
    let count = value.chars().count();
    count <= max_chars && !value.chars().any(|c| c == '\0' || c == '\n' || c == '\r')
}

#[cfg(test)]
mod tests {
    use super::contains_bounded;

    #[test]
    fn boundaries_reject_embedded_words() {
        assert!(!contains_bounded("citation", "citi"));
        assert!(!contains_bounded("payment", "pay"));
        assert!(!contains_bounded("chaser", "chase"));
        assert!(!contains_bounded("embankment", "bank"));
        assert!(contains_bounded("Chase Bank - Cards", "chase"));
        assert!(contains_bounded("MyChart.exe", "mychart"));
        assert!(contains_bounded("pay now", "pay now"));
        assert!(contains_bounded("Please Pay Now.", "pay now"));
        assert!(!contains_bounded("payload", "pay"));
    }
}
