//! Run a shell string or an argument vector on a sandbox.

use std::fmt::Write as _;
use std::io::{IsTerminal, Read, Write};

use crate::boat::{BoatApi, ExecRequest, HttpBoat};
use crate::bootstrap;
use crate::config;
use crate::error::{Result, redact};
use crate::shell::quote;

const EXEC_TIMEOUT: u32 = 600;

pub fn run(id: &str, cmd: &[String]) -> Result<i32> {
    bootstrap::check_sandbox_id(id)?;
    let cfg = config::load()?;
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    let mut input = Vec::new();
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        stdin.lock().read_to_end(&mut input)?;
    }
    run_with_input(&boat, id, cmd, &input)
}

pub fn run_with(boat: &dyn BoatApi, id: &str, cmd: &[String]) -> Result<i32> {
    run_with_input(boat, id, cmd, &[])
}

fn remote_command(cmd: &[String], input: &[u8]) -> String {
    // The command endpoint accepts a POSIX shell string. Keep inherited
    // provider credentials out of the shell which evaluates user input.
    let script = match cmd {
        [script] => script.clone(),
        args => args
            .iter()
            .map(|arg| quote(arg))
            .collect::<Vec<_>>()
            .join(" "),
    };
    // Filter names in the process environment itself. Values never pass through
    // shell syntax, a line-oriented parser, or the launcher's argument vector.
    const FILTER: &str = r#"delete @ENV{grep { /\ACHATGPT_/i || /(?:_TOKEN|_KEY|_PASSWORD|_SECRET|_CREDENTIALS?)\z/i } keys %ENV};
exec {"/bin/sh"} "/bin/sh", "-c", $ARGV[0]; exit 126"#;
    let child = format!(
        "/usr/bin/perl -f -e {} -- {}",
        quote(FILTER),
        quote(&script)
    );
    if input.is_empty() {
        return format!("{child} </dev/null");
    }

    // POSIX printf %b decodes octal bytes, including NUL, without adding a newline.
    let mut command = String::from("printf '%b' '");
    for byte in input {
        write!(command, "\\0{byte:03o}").expect("write to string");
    }
    write!(command, "' | {child}").expect("write to string");
    command
}

fn run_with_input(boat: &dyn BoatApi, id: &str, cmd: &[String], input: &[u8]) -> Result<i32> {
    bootstrap::check_sandbox_id(id)?;
    let req = ExecRequest {
        command: remote_command(cmd, input),
        timeout_seconds: EXEC_TIMEOUT,
        ..ExecRequest::default()
    };
    let out = boat.exec(id, &req)?;
    print!("{}", redact(&out.stdout));
    std::io::stdout().flush()?;
    eprint!("{}", redact(&out.stderr));
    if out.timed_out {
        eprintln!("kifune: the command timed out after {EXEC_TIMEOUT} s");
        return Ok(124);
    }
    Ok(out.exit_code.unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn clean_shell_preserves_arguments_binary_input_and_eof() {
        let shell = if cfg!(windows) {
            std::path::PathBuf::from(std::env::var_os("ProgramFiles").unwrap())
                .join("Git/bin/bash.exe")
        } else {
            "/bin/sh".into()
        };
        let marker = "test-only-opaque-value";
        let credential = format!("first line\n{marker} ' \" $(exit 19)");
        let script =
            "printf '%s|%s|%s\\n' \"$1\" \"$2\" \"$3\"\ncat\nenv\nset\nenv >&2\nset >&2\nexit 7";
        let args = ["sh", "-c", script, "sh", "a b", "", "x'y;$z"].map(String::from);
        let public = "space = ' \" $(exit 19) `exit 20`\nsecond line";
        let settings = [
            ("USER", "fixture-user"),
            ("LANG", "C"),
            ("LC_MESSAGES", "C"),
            ("TMPDIR", "/tmp"),
            ("SHELL", "/bin/sh"),
            ("TERM", "dumb"),
            ("DOCKER_HOST", "unix:///tmp/fixture.sock"),
            ("CUSTOM_SETTING", public),
        ];
        let credentials = [
            "ASCII_TOKEN",
            "CHATGPT_SESSION",
            "OPENAI_API_KEY",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CUSTOM_TOKEN",
            "CUSTOM_KEY",
            "TEST_PROVIDER_CREDENTIAL",
        ];
        let output = Command::new(shell)
            .args(["-c", &remote_command(&args, b"a\0b\n")])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", "/tmp")
            .envs(settings)
            .envs(credentials.map(|name| (name, credential.as_str())))
            .output()
            .expect("local POSIX test shell");
        for stream in [&output.stdout, &output.stderr] {
            assert!(!stream.windows(marker.len()).any(|w| w == marker.as_bytes()));
        }
        assert!(output.stdout.starts_with(b"a b||x'y;$z\na\0b\n"));
        for (name, value) in settings {
            let expected = format!("{name}={value}\n");
            for stream in [&output.stdout, &output.stderr] {
                assert!(
                    stream
                        .windows(expected.len())
                        .any(|w| w == expected.as_bytes()),
                    "missing {name}"
                );
            }
        }
        assert_eq!(output.status.code(), Some(7));
    }
}
