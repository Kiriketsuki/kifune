//! URL encoding and sandbox id checks. kifune builds every boat URL by hand,
//! so these two helpers stop path and query injection.

use std::fmt::Write as _;

use crate::error::{Error, Result, redact};

/// Percent-encodes `s` for a path segment or a query value. Only the RFC 3986
/// unreserved characters stay as they are, so `/`, `?`, `&` and `=` all get
/// encoded.
pub(crate) fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Accepts only ids of the form `bx_` plus 8 lowercase letters or digits.
/// kifune rejects any other id before it sends a request.
pub(crate) fn check_id(id: &str) -> Result<&str> {
    let tail_ok = id.strip_prefix("bx_").is_some_and(|t| {
        t.len() == 8
            && t.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    if tail_ok {
        Ok(id)
    } else {
        Err(Error::Usage(redact(&format!(
            "invalid sandbox id {id:?}: expected bx_ and 8 lowercase letters or digits"
        ))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_reserved_characters() {
        assert_eq!(encode_component("kifune=1"), "kifune%3D1");
        assert_eq!(encode_component("a b/c?d&e#f"), "a%20b%2Fc%3Fd%26e%23f");
        assert_eq!(encode_component("kifune.repo=o.n"), "kifune.repo%3Do.n");
    }

    #[test]
    fn keeps_unreserved_characters() {
        assert_eq!(encode_component("AZaz09-._~"), "AZaz09-._~");
        assert_eq!(encode_component(""), "");
    }

    #[test]
    fn encodes_non_ascii_as_utf8_bytes() {
        assert_eq!(encode_component("é"), "%C3%A9");
        assert_eq!(encode_component("%"), "%25");
    }

    #[test]
    fn accepts_valid_ids() {
        assert!(check_id("bx_example1").is_ok());
        assert!(check_id("bx_00000000").is_ok());
    }

    #[test]
    fn rejects_bad_ids() {
        let bad = [
            "",
            "bx_",
            "bx_s97ju62",
            "bx_example15",
            "bx_example1",
            "bx_../../x",
            "bx_s97ju62/",
            "../sandboxes",
            "bx_s97ju62%",
            "xx_example1",
            "bx_s97ju62é",
        ];
        for id in bad {
            let err = check_id(id).unwrap_err();
            assert!(matches!(err, Error::Usage(_)), "id {id:?}");
        }
    }
}
