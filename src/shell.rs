//! Quoting for values that kifune places in a remote shell string.
//!
//! boat exec runs a shell string, so every value that kifune puts into that
//! string goes through `quote`. One helper keeps the escaping rule in one place.

/// Wraps `s` in POSIX single quotes.
///
/// A single-quoted string has no special characters except the quote itself.
/// Each `'` becomes `'\''`: close the quote, add an escaped quote, reopen.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn plain_word() {
        assert_eq!(quote("kifune"), "'kifune'");
    }

    #[test]
    fn empty_string() {
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn semicolon() {
        assert_eq!(quote("a; rm -rf /"), "'a; rm -rf /'");
    }

    #[test]
    fn command_substitution() {
        assert_eq!(quote("$(id)"), "'$(id)'");
    }

    #[test]
    fn backtick() {
        assert_eq!(quote("`id`"), "'`id`'");
    }

    #[test]
    fn space() {
        assert_eq!(quote("a b"), "'a b'");
    }

    #[test]
    fn newline() {
        assert_eq!(quote("a\nb"), "'a\nb'");
    }

    #[test]
    fn single_quote() {
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn only_quotes() {
        assert_eq!(quote("''"), r"''\'''\'''");
    }

    /// Runs each quoted value through a real `sh` and checks that the shell
    /// gives back the exact input. Windows CI has no guaranteed `sh`.
    #[cfg(unix)]
    #[test]
    fn round_trips_through_sh() {
        let hostile = [
            "plain",
            "",
            "a; echo pwned",
            "$(echo pwned)",
            "`echo pwned`",
            "two words",
            "line1\nline2",
            "it's",
            "'; echo pwned; '",
            "$HOME * ? [a] \\ \"",
        ];
        for s in hostile {
            let script = format!("printf %s {}", quote(s));
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(&script)
                .output()
                .expect("sh runs");
            assert_eq!(String::from_utf8_lossy(&out.stdout), s, "script: {script}");
        }
    }
}
