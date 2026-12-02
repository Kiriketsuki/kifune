//! Masks email-shaped text in the machine-readable stats and doctor output.
//!
//! A boat account that signs in with email has that email as its `/me`
//! login. boat can also put the email in a block reason or an error
//! message. `--json` and `--export` output gets pasted and piped, so each
//! boat-supplied string there passes through `mask`. `doctor --json` masks
//! each detail and fix. The terminal output keeps the full text, because
//! only the user sees it.

use serde::Serializer;

/// The mask that replaces the local part after its first character.
const MASK: &str = "***";

/// The local part is every character before the `@` back to whitespace or
/// a delimiter. The set is wider than RFC 5321 allows, so an odd login
/// such as `o'brien` or a non-ASCII name still masks in full.
fn is_local_char(c: char) -> bool {
    !c.is_whitespace()
        && !matches!(
            c,
            '@' | '"' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | ':' | '`'
        )
}

fn is_domain_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-')
}

/// Masks each `local@domain` in `text`. The first character of the local
/// part stays, the rest becomes `***`, and the domain stays. So
/// `octo.user@example.com` gives `o***@example.com`. An `@` with no local
/// part before it or no domain after it stays as it is.
pub fn mask(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        while i < chars.len() && is_local_char(chars[i]) {
            i += 1;
        }
        let local = &chars[start..i];
        let at = i;
        let has_domain =
            chars.get(at) == Some(&'@') && chars.get(at + 1).is_some_and(|&c| is_domain_char(c));
        match (local.first(), has_domain) {
            (Some(&first), true) => {
                out.push(first);
                out.push_str(MASK);
                out.push('@');
                i = at + 1;
            }
            _ => {
                out.extend(local);
                if let Some(&c) = chars.get(i) {
                    out.push(c);
                    i += 1;
                }
            }
        }
    }
    out
}

/// Serializes a string through `mask`.
pub fn masked<T: AsRef<str>, S: Serializer>(text: &T, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&mask(text.as_ref()))
}

/// Serializes an optional string through `mask`.
pub fn masked_opt<S: Serializer>(text: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
    match text {
        Some(t) => s.serialize_some(&mask(t)),
        None => s.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_email_keeps_its_first_character_and_domain() {
        assert_eq!(mask("octo.user@example.com"), "o***@example.com");
    }

    #[test]
    fn an_email_inside_text_is_masked() {
        assert_eq!(
            mask("account octo-user+x@example.com is blocked (a@b.io)"),
            "account o***@example.com is blocked (a***@b.io)"
        );
    }

    #[test]
    fn text_with_no_email_passes_unchanged() {
        for t in ["octo-user", "@mention", "trailing@", "a @ b", "", "café"] {
            assert_eq!(mask(t), t);
        }
    }

    #[test]
    fn an_uppercase_email_is_masked() {
        assert_eq!(mask("Octo.User@Example.COM"), "O***@Example.COM");
    }

    #[test]
    fn odd_local_parts_mask_in_full() {
        assert_eq!(mask("o'brien@x.com"), "o***@x.com");
        assert_eq!(mask("jöhn@x.com"), "j***@x.com");
        assert_eq!(mask("a~!#=&b@x.com"), "a***@x.com");
        assert_eq!(mask("<octo.user@x.com>"), "<o***@x.com>");
    }

    #[test]
    fn mask_is_idempotent() {
        for t in [
            "octo.user@example.com",
            "o'brien@x.com",
            "a1@x.io,b2@y.io",
            "plain",
        ] {
            let once = mask(t);
            assert_eq!(mask(&once), once, "{t}");
        }
    }

    #[test]
    fn a_login_with_a_bare_host_is_masked() {
        assert_eq!(mask("user@host"), "u***@host");
    }

    #[test]
    fn two_emails_are_both_masked() {
        assert_eq!(mask("a1@x.io,b2@y.io"), "a***@x.io,b***@y.io");
    }
}
