//! The job that a sandbox ran, and how the run ended.
//!
//! An agent passes the job as free text, for example `cargo test
//! --workspace`. kifune never stores that text. It keeps the text in
//! memory only long enough to sort it into a `JobKind` and to pick a label
//! from a fixed vocabulary. See `label` for the vocabulary.

use serde::{Deserialize, Deserializer, Serialize};

mod label;

pub use label::{Label, OTHER as OTHER_LABEL, SUBCOMMANDS, TOOLS};

/// The kind of work that a sandbox ran.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Test,
    Build,
    Lint,
    Bench,
    /// A job that fits no other kind, or a kind that this kifune does not
    /// know.
    #[serde(other)]
    Other,
}

/// How the work on a sandbox ended, as the agent reports it at `down`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
    Cancel,
}

/// The words that `Outcome::from_word` accepts, for usage and tool errors.
pub const OUTCOME_WORDS: &str = "pass, fail or cancel";

impl Outcome {
    /// Reads `pass`, `fail` or `cancel`. Any other word gives `None`.
    pub fn from_word(word: &str) -> Option<Outcome> {
        match word.trim() {
            "pass" => Some(Outcome::Pass),
            "fail" => Some(Outcome::Fail),
            "cancel" => Some(Outcome::Cancel),
            _ => None,
        }
    }
}

/// The job fields of one `up` line. It holds no job text, only the kind
/// and a label from the fixed vocabulary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub kind: JobKind,
    /// `other`, `<tool>` or `<tool> <subcommand>`, built from `TOOLS` and
    /// `SUBCOMMANDS` only.
    pub label: String,
}

impl Job {
    /// Sorts `raw` and picks its label. A blank job gives `None`. The kind
    /// comes from the program, then the subcommand, then `classify`.
    pub fn new(raw: &str) -> Option<Job> {
        if raw.trim().is_empty() {
            return None;
        }
        let label = Label::of(raw);
        let kind = label
            .tool_kind()
            .or_else(|| label.kind())
            .unwrap_or_else(|| classify(raw));
        Some(Job {
            kind,
            label: label.text(),
        })
    }
}

/// Sorts a job text into a kind. The first match in the order bench, test,
/// lint, build wins, so `cargo bench` is a bench and `make test` is a test.
pub fn classify(raw: &str) -> JobKind {
    let lower = raw.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if has(&words, |w| {
        w.starts_with("bench") || matches!(w, "criterion" | "hyperfine")
    }) {
        JobKind::Bench
    } else if has(&words, |w| w.starts_with("test") || TEST_WORDS.contains(&w)) {
        JobKind::Test
    } else if has(&words, |w| w.contains("lint") || LINT_WORDS.contains(&w)) {
        JobKind::Lint
    } else if has(&words, |w| {
        w.starts_with("build") || BUILD_WORDS.contains(&w)
    }) {
        JobKind::Build
    } else {
        JobKind::Other
    }
}

fn has(words: &[&str], f: impl Fn(&str) -> bool) -> bool {
    words.iter().any(|w| f(w))
}

const TEST_WORDS: [&str; 9] = [
    "pytest", "vitest", "jest", "nextest", "mocha", "rspec", "ctest", "phpunit", "tox",
];
const LINT_WORDS: [&str; 10] = [
    "clippy",
    "ruff",
    "flake8",
    "mypy",
    "vet",
    "fmt",
    "rustfmt",
    "prettier",
    "shellcheck",
    "typecheck",
];
const BUILD_WORDS: [&str; 10] = [
    "make", "cmake", "ninja", "compile", "tsc", "bazel", "check", "msbuild", "webpack", "esbuild",
];

/// Reads an optional field and gives `None` for a value of the wrong type
/// or an unknown word. A line from a newer kifune then still reads, so its
/// cost still counts.
pub fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(classify("cargo test --workspace"), JobKind::Test);
        assert_eq!(classify("pytest -n 2 tests/"), JobKind::Test);
        assert_eq!(classify("npx vitest run"), JobKind::Test);
        assert_eq!(classify("go test -p 2 ./..."), JobKind::Test);
        assert_eq!(classify("cargo bench"), JobKind::Bench);
        assert_eq!(
            classify("cargo clippy --all-targets -- -D warnings"),
            JobKind::Lint
        );
        assert_eq!(classify("golangci-lint run"), JobKind::Lint);
        assert_eq!(classify("npm run build"), JobKind::Build);
        assert_eq!(classify("make -j4"), JobKind::Build);
        assert_eq!(classify("make test"), JobKind::Test);
        assert_eq!(classify("docker pull app:latest"), JobKind::Other);
        assert_eq!(classify(""), JobKind::Other);
    }

    #[test]
    fn job_keeps_the_kind_and_the_label_only() {
        let j = Job::new("API_TOKEN=hunter2 cargo test --workspace").unwrap();
        assert_eq!((j.kind, j.label.as_str()), (JobKind::Test, "cargo test"));
        let j = Job::new("--x hunter2 test").unwrap();
        assert_eq!((j.kind, j.label.as_str()), (JobKind::Test, "other"));
        let j = Job::new("ruff check src").unwrap();
        assert_eq!((j.kind, j.label.as_str()), (JobKind::Lint, "ruff check"));
        let j = Job::new("npm run build").unwrap();
        assert_eq!((j.kind, j.label.as_str()), (JobKind::Build, "npm run"));
    }

    #[test]
    fn blank_job_is_none() {
        assert_eq!(
            Job::new(
                "  
	 "
            ),
            None
        );
        assert_eq!(Job::new(""), None);
    }

    #[test]
    fn outcome_words() {
        assert_eq!(Outcome::from_word("pass"), Some(Outcome::Pass));
        assert_eq!(Outcome::from_word("fail"), Some(Outcome::Fail));
        assert_eq!(Outcome::from_word("cancel"), Some(Outcome::Cancel));
        assert_eq!(Outcome::from_word("ok"), None);
    }
}
