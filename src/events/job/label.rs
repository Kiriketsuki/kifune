//! The job label: a program and a subcommand from a fixed vocabulary.
//!
//! kifune never copies a word from the job text into the label. It looks
//! for the first word of the first line whose basename is in `TOOLS`, and
//! then for an exact `SUBCOMMANDS` word right after it. The label is built
//! from the vocabulary entries, not from the input, so no secret in the
//! input can reach it. A job with no known program gets `other`.

use super::JobKind;

/// The label of a job with no program from `TOOLS`.
pub const OTHER: &str = "other";

/// The programs that a label can name.
pub const TOOLS: [&str; 32] = [
    "cargo",
    "rustc",
    "go",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "deno",
    "node",
    "npx",
    "python",
    "python3",
    "pytest",
    "uv",
    "tox",
    "make",
    "cmake",
    "ninja",
    "bazel",
    "gradle",
    "mvn",
    "dotnet",
    "docker",
    "podman",
    "tsc",
    "vitest",
    "jest",
    "playwright",
    "eslint",
    "ruff",
    "mypy",
    "clippy-driver",
];

/// The subcommands that a label can name after its program.
pub const SUBCOMMANDS: [&str; 14] = [
    "test", "build", "check", "clippy", "bench", "run", "lint", "fmt", "install", "ci", "compose",
    "exec", "nextest", "doc",
];

/// A label from the vocabulary. Each part is a `'static` entry of `TOOLS`
/// or `SUBCOMMANDS`, never a slice of the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label {
    pub tool: Option<&'static str>,
    pub sub: Option<&'static str>,
}

impl Label {
    /// Finds the program and the subcommand in the first line of `raw`.
    pub fn of(raw: &str) -> Label {
        let words: Vec<&str> = raw
            .lines()
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        for (i, word) in words.iter().enumerate() {
            if let Some(tool) = vocab(&TOOLS, basename(word)) {
                let sub = words.get(i + 1).and_then(|w| vocab(&SUBCOMMANDS, w));
                return Label {
                    tool: Some(tool),
                    sub,
                };
            }
        }
        Label {
            tool: None,
            sub: None,
        }
    }

    /// Returns `other`, `<tool>` or `<tool> <sub>`.
    pub fn text(&self) -> String {
        match (self.tool, self.sub) {
            (None, _) => OTHER.to_string(),
            (Some(t), None) => t.to_string(),
            (Some(t), Some(s)) => format!("{t} {s}"),
        }
    }

    /// The job kind that the vocabulary implies, or `None` when the label
    /// says nothing about the kind.
    pub fn kind(&self) -> Option<JobKind> {
        match self.sub? {
            "test" | "nextest" => Some(JobKind::Test),
            "bench" => Some(JobKind::Bench),
            "clippy" | "lint" | "fmt" => Some(JobKind::Lint),
            "build" | "check" => Some(JobKind::Build),
            _ => None,
        }
    }

    /// The kind that the program alone implies, such as `pytest`.
    pub fn tool_kind(&self) -> Option<JobKind> {
        match self.tool? {
            "pytest" | "tox" | "vitest" | "jest" | "playwright" => Some(JobKind::Test),
            "eslint" | "ruff" | "mypy" | "clippy-driver" => Some(JobKind::Lint),
            "tsc" | "rustc" => Some(JobKind::Build),
            _ => None,
        }
    }
}

/// Returns the vocabulary entry equal to `word`. The result is the
/// `'static` entry, so the caller never holds a slice of the input.
fn vocab(list: &[&'static str], word: &str) -> Option<&'static str> {
    list.iter().copied().find(|v| *v == word)
}

/// The last path part of `word`, for `/` and `\` paths, without a `.exe`
/// suffix. kifune drops `.exe` on every OS, so a Windows path in a job
/// from any machine reads the same.
fn basename(word: &str) -> &str {
    let base = word.rsplit(['/', '\\']).next().unwrap_or_default();
    base.strip_suffix(".exe").unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn l(s: &str) -> String {
        Label::of(s).text()
    }

    #[test]
    fn programs_and_subcommands() {
        assert_eq!(l("cargo test --workspace"), "cargo test");
        assert_eq!(l("npm run build"), "npm run");
        assert_eq!(l("mysql -phunter2 db"), "other");
        assert_eq!(l("PASSWORD=x make"), "make");
        assert_eq!(l("pytest -n 2 tests/"), "pytest");
        assert_eq!(l("/usr/bin/go test ./..."), "go test");
        assert_eq!(
            l("C:\\Users\\me\\.cargo\\bin\\cargo.exe clippy"),
            "cargo clippy"
        );
        assert_eq!(
            l("HEAVY_MAX_LOAD=20 ~/.local/share/agent-governor/heavy.sh cargo nextest run"),
            "cargo nextest"
        );
        assert_eq!(l("docker compose up"), "docker compose");
        assert_eq!(l(""), "other");
    }

    #[test]
    fn only_the_first_line_counts() {
        assert_eq!(l("echo hi\ncargo test"), "other");
        assert_eq!(l("cargo build\nhunter2"), "cargo build");
    }

    #[test]
    fn a_subcommand_must_follow_the_program_at_once() {
        assert_eq!(l("cargo --token hunter2 test"), "cargo");
        assert_eq!(l("make hunter2"), "make");
        assert_eq!(l("cargo TEST"), "cargo");
    }

    #[test]
    fn kinds_from_the_vocabulary() {
        assert_eq!(Label::of("cargo bench").kind(), Some(JobKind::Bench));
        assert_eq!(Label::of("cargo clippy").kind(), Some(JobKind::Lint));
        assert_eq!(Label::of("go build ./...").kind(), Some(JobKind::Build));
        assert_eq!(Label::of("npm run x").kind(), None);
        assert_eq!(Label::of("pytest").tool_kind(), Some(JobKind::Test));
        assert_eq!(Label::of("ruff check").tool_kind(), Some(JobKind::Lint));
    }

    /// Every leak input from the mask rounds and the three reviews of PR
    /// 32. The secret words must never reach a label.
    const LEAKS: [&str; 36] = [
        "psql postgres://app:hunter2@db.example.test/app?sslmode=require",
        "tool login dXNlcjpodW50ZXIyaHVudGVyMmh1bnRlcjI=",
        "tool dXNlcjpodW50ZXIyaHVudGVyMmh1bnRlcjI",
        "bash -c \"tool --token abc123 && make\"&& echo",
        "bash -c \"curl -u admin:hunter2 https://x\";",
        "bash -c \"curl -u admin:hunter2 https://x",
        "sshpass -p hunter2 ssh host",
        "docker login -u me -p hunter2",
        "mysql -uroot -phunter2 db",
        "tool --pass hunter2",
        "aws configure set aws_secret_access_key wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "curl -d '{\"password\":\"hunter2\"}' https://x",
        "curl https://x/api?password=hunter2",
        "curl -u'admin:hunter2' https://x",
        "sudo mysql -phunter2 db",
        "time mysql -phunter2 db",
        "kubectl exec pod -- mysql -phunter2 db",
        "ssh host mysql -phunter2",
        "curl -d \"{\\\"password\\\":\\\"hunter2\\\"}\" https://x",
        "redis-cli -a hunter2 ping",
        "echo Bearer abc123",
        "vault write token hunter2",
        "API_TOKEN=hunter2 cargo test --token abc123",
        "git clone https://admin:hunter2@github.com/o/r",
        "sudo -n mytool --token hunter2",
        "sudo --user root mytool hunter2",
        "cargo test\nhunter2 --token abc123",
        "true\ncargo hunter2",
        "tool admin:hunter2",
        "tool deadbeefcafebabe",
        "hunter2",
        "deadbeefcafebabe cargo test",
        "cargo hunter2 test",
        "docker run -e PASSWORD=hunter2 app",
        "npx hunter2",
        "make admin:hunter2",
    ];

    const SECRETS: [&str; 9] = [
        "hunter2", "abc123", "admin", "root", "me", "deadbeef", "dXNl", "wJal", "mytool",
    ];

    fn in_vocabulary(label: &str) -> bool {
        if label == OTHER || TOOLS.contains(&label) {
            return true;
        }
        label
            .split_once(' ')
            .is_some_and(|(t, s)| TOOLS.contains(&t) && SUBCOMMANDS.contains(&s))
    }

    #[test]
    fn no_leak_input_puts_a_secret_in_the_label() {
        let gh = format!("cargo ghp_{}", "a".repeat(36));
        let jwt = "npx eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJlMTIz";
        for input in LEAKS.iter().copied().chain([gh.as_str(), jwt]) {
            let got = l(input);
            assert!(in_vocabulary(&got), "{input:?} gave {got:?}");
            for secret in SECRETS.iter().chain(&["ghp_", "eyJ"]) {
                let words: Vec<&str> = got.split(' ').collect();
                assert!(!words.contains(secret), "{input:?} gave {got:?}");
                assert!(!got.contains("hunter2") && !got.contains("ghp_"));
            }
        }
    }

    fn word() -> impl Strategy<Value = String> {
        prop_oneof![
            prop::sample::select(TOOLS.to_vec()).prop_map(str::to_string),
            prop::sample::select(SUBCOMMANDS.to_vec()).prop_map(str::to_string),
            "\\PC{0,16}",
            "[a-z/\\\\.]{1,12}",
        ]
    }

    fn text() -> impl Strategy<Value = String> {
        (
            prop::collection::vec(word(), 0..10),
            prop::collection::vec(prop::sample::select(vec![" ", "\n", "\t", "  "]), 10),
        )
            .prop_map(|(words, seps)| {
                words
                    .iter()
                    .zip(seps.iter().cycle())
                    .map(|(w, s)| format!("{w}{s}"))
                    .collect()
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2_000))]

        #[test]
        fn the_label_is_always_in_the_vocabulary(input in text()) {
            let got = l(&input);
            prop_assert!(in_vocabulary(&got), "{:?} gave {:?}", input, got);
        }

        #[test]
        fn any_text_gives_a_vocabulary_label(input in "\\PC{0,80}") {
            let got = l(&input);
            prop_assert!(in_vocabulary(&got), "{:?} gave {:?}", input, got);
        }
    }
}
