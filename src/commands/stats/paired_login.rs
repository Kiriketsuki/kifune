//! Per-user login registration for the stats listener.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::t3::{hide_window, run_captured_tree};

const REGISTERED: &str = "registration.json";
const ENVIRONMENT: &str = "export-environment.json";

pub fn registered(root: &Path) -> bool {
    root.join(REGISTERED).is_file()
}

pub fn install(root: &Path, helper: &Path) -> Result<()> {
    let executable = std::env::current_exe()?;
    let mut environment = BTreeMap::new();
    for name in [
        "KIFUNE_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        if let Some(value) = std::env::var_os(name) {
            let value = value
                .into_string()
                .map_err(|_| Error::Config(format!("{name} is not UTF-8")))?;
            let value = if name == "KIFUNE_HOME" && !value.is_empty() {
                utf8(&std::path::absolute(value)?)?.to_owned()
            } else {
                value
            };
            environment.insert(name, value);
        }
    }
    crate::state::write_atomic_private(&root.join(ENVIRONMENT), &environment)?;
    let args = [
        PathBuf::from("serve"),
        root.join("identity.json"),
        root.join("pairs.json"),
        executable,
        root.join(ENVIRONMENT),
    ];
    let label = label(root);
    let registration = platform::registration(&label)?;
    crate::state::write_atomic_private(&root.join(REGISTERED), &registration)?;
    platform::install(&label, &registration, helper, &args)
}

pub fn remove(root: &Path) -> Result<()> {
    let marker = root.join(REGISTERED);
    let payload = match fs::read(&marker) {
        Ok(payload) => payload,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let registration: Option<PathBuf> = serde_json::from_slice(&payload)?;
    platform::remove(&label(root), &registration)?;
    fs::remove_file(marker)?;
    Ok(())
}

fn label(root: &Path) -> String {
    let path = root.to_string_lossy();
    let hash = ring::digest::digest(&ring::digest::SHA256, path.as_bytes());
    let id: String = hash.as_ref()[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("com.kifune.stats.{id}")
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|s| !s.contains(['\r', '\n']))
        .ok_or_else(|| Error::Config("unsupported stats listener path".into()))
}

fn manager(program: &str, args: &[&str], allow_failure: bool) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let output = run_captured_tree(cmd, Duration::from_secs(15))?.ok_or_else(|| {
        Error::Timeout(format!(
            "{program} timed out configuring the stats listener"
        ))
    })?;
    if output.status.success() || allow_failure {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "{program} could not configure the stats listener: {}",
            output.stderr.trim()
        )))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;

    pub fn registration(label: &str) -> Result<Option<PathBuf>> {
        let dir = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
            .ok_or_else(|| Error::Config("cannot find the user systemd directory".into()))?;
        Ok(Some(
            dir.join("systemd/user").join(format!("{label}.service")),
        ))
    }

    fn quote(path: &Path) -> Result<String> {
        let value = utf8(path)?
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%");
        Ok(format!("\"{value}\""))
    }

    pub fn install(
        label: &str,
        path: &Option<PathBuf>,
        helper: &Path,
        args: &[PathBuf],
    ) -> Result<()> {
        let path = path.as_deref().expect("systemd service file");
        let command = std::iter::once(helper)
            .chain(args.iter().map(PathBuf::as_path))
            .map(quote)
            .collect::<Result<Vec<_>>>()?
            .join(" ");
        fs::create_dir_all(path.parent().expect("systemd service directory"))?;
        let text = format!(
            "[Unit]\nDescription=Kifune stats listener\nStartLimitIntervalSec=0\n\n[Service]\nExecStart=:{command}\nRestart=on-failure\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n"
        );
        crate::config::migrate::write_atomic(path, &text)?;
        let unit = format!("{label}.service");
        manager("systemctl", &["--user", "daemon-reload"], false)?;
        manager("systemctl", &["--user", "enable", "--now", &unit], false)
    }

    pub fn remove(label: &str, path: &Option<PathBuf>) -> Result<()> {
        let path = path.as_deref().expect("systemd service file");
        if path.exists() {
            let unit = format!("{label}.service");
            manager("systemctl", &["--user", "disable", "--now", &unit], false)?;
            fs::remove_file(path)?;
            manager("systemctl", &["--user", "daemon-reload"], false)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    pub fn registration(label: &str) -> Result<Option<PathBuf>> {
        let home = std::env::var_os("HOME")
            .ok_or_else(|| Error::Config("cannot find the user LaunchAgents directory".into()))?;
        Ok(Some(
            PathBuf::from(home)
                .join("Library/LaunchAgents")
                .join(format!("{label}.plist")),
        ))
    }

    fn xml(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn domain() -> String {
        format!("gui/{}", unsafe { libc::geteuid() })
    }

    pub fn install(
        label: &str,
        path: &Option<PathBuf>,
        helper: &Path,
        args: &[PathBuf],
    ) -> Result<()> {
        let path = path.as_deref().expect("LaunchAgents plist");
        let args = std::iter::once(helper)
            .chain(args.iter().map(PathBuf::as_path))
            .map(|arg| Ok(format!("<string>{}</string>", xml(utf8(arg)?))))
            .collect::<Result<Vec<_>>>()?
            .join("\n");
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array>{args}</array><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>10</integer></dict></plist>\n"
        );
        fs::create_dir_all(path.parent().expect("LaunchAgents directory"))?;
        let domain = domain();
        if path.exists() {
            manager(
                "launchctl",
                &["bootout", &format!("{domain}/{label}")],
                true,
            )?;
        }
        crate::config::migrate::write_atomic(path, &text)?;
        manager("launchctl", &["bootstrap", &domain, utf8(path)?], false)
    }

    pub fn remove(label: &str, path: &Option<PathBuf>) -> Result<()> {
        let path = path.as_deref().expect("LaunchAgents plist");
        if path.exists() {
            manager(
                "launchctl",
                &["bootout", &format!("{}/{label}", domain())],
                true,
            )?;
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use super::*;

    pub fn registration(_: &str) -> Result<Option<PathBuf>> {
        Ok(None)
    }

    fn literal(value: &str) -> String {
        format!("'{}'", value.replace('\'', "''"))
    }

    pub fn install(
        label: &str,
        _: &Option<PathBuf>,
        helper: &Path,
        args: &[PathBuf],
    ) -> Result<()> {
        let args = args
            .iter()
            .map(|arg| Ok(format!("\"{}\"", utf8(arg)?)))
            .collect::<Result<Vec<_>>>()?
            .join(" ");
        let exe = literal(utf8(helper)?);
        let args = literal(&args);
        let script = format!(
            "$ErrorActionPreference='Stop'; \
             $user=[Security.Principal.WindowsIdentity]::GetCurrent().Name; \
             $action=New-ScheduledTaskAction -Execute {exe} -Argument {args}; \
             $trigger=New-ScheduledTaskTrigger -AtLogOn -User $user; \
             $principal=New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited; \
             $settings=New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1); \
             Register-ScheduledTask -TaskName '{label}' -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null; \
             Start-ScheduledTask -TaskName '{label}'"
        );
        manager(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", &script],
            false,
        )
    }

    pub fn remove(label: &str, _: &Option<PathBuf>) -> Result<()> {
        let script = format!(
            "$ErrorActionPreference='Stop'; \
             if (Get-ScheduledTask -TaskName '{label}' -ErrorAction SilentlyContinue) {{ \
                 Stop-ScheduledTask -TaskName '{label}'; \
                 for ($i=0; $i -lt 50 -and (Get-ScheduledTask -TaskName '{label}').State -eq 'Running'; $i++) {{ \
                     Start-Sleep -Milliseconds 100 \
                 }}; \
                 if ((Get-ScheduledTask -TaskName '{label}').State -eq 'Running') {{ throw 'Stats listener is still running' }}; \
                 Unregister-ScheduledTask -TaskName '{label}' -Confirm:$false \
             }}"
        );
        manager(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", &script],
            false,
        )
    }
}
