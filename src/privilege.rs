//! Running single steps as root.

use anyhow::{bail, Context, Result};
use std::io::{IsTerminal, Write};
use std::process::{Command, Stdio};

pub fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn which(cmd: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    let found = path
        .split(':')
        .chain(["/usr/sbin", "/sbin", "/usr/local/sbin"])
        .map(|d| std::path::Path::new(d).join(cmd))
        .find(|p| p.is_file());
    found
}

/// How to obtain root for one step.
pub enum Auth {
    Terminal,
    Window,
    /// Sudo, using credentials it already has.
    Cached,
    Password(String),
}

pub const WRONG_PASSWORD: &str = "That password did not work. Try again.";

/// Would sudo ask for a password?
pub fn wants_password() -> bool {
    let quiet = Command::new("sudo")
        .args(["-n", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    which("sudo").is_some() && !quiet.is_ok_and(|s| s.success())
}

/// Run a script; pass values as args.
pub fn run(why: &str, script: &str, args: &[&str], auth: &Auth) -> Result<()> {
    let tty = std::io::stdin().is_terminal();
    let sudo = which("sudo");
    let pkexec = which("pkexec");
    let window = matches!(auth, Auth::Window) || !tty;
    let silent = matches!(auth, Auth::Cached | Auth::Password(_));
    let mark = if silent { "echo linugon-root; exec </dev/null; " } else { "" };
    let script = format!("{mark}PATH=$PATH:/usr/sbin:/sbin; {script}");
    let mut cmd = match (sudo.or_else(|| which("doas").filter(|_| !silent)), pkexec) {
        (Some(s), _) if silent => {
            let mut c = Command::new(s);
            c.args(if matches!(auth, Auth::Cached) { &["-n"][..] } else { &["-S", "-p", ""][..] });
            c
        }
        (_, Some(p)) if window || silent => Command::new(p),
        (Some(s), _) => Command::new(s),
        (_, Some(p)) => Command::new(p),
        _ => bail!("need sudo, doas or pkexec to {why}"),
    };
    cmd.args(["/bin/sh", "-c", &script, "linugon"]).args(args);
    if !silent {
        println!("  Administrator access is needed to {why}.");
        let ok = cmd.status().context("cannot ask for administrator access")?.success();
        if !ok {
            bail!("could not {why}: access was refused or the command failed");
        }
        return Ok(());
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot ask for administrator access")?;
    let mut input = child.stdin.take().unwrap();
    if let Auth::Password(p) = auth {
        let _ = input.write_all(format!("{p}\n").as_bytes());
    }
    drop(input);
    let out = child.wait_with_output()?;
    // The marker proves the password worked.
    if !String::from_utf8_lossy(&out.stdout).contains("linugon-root") {
        bail!(WRONG_PASSWORD);
    }
    if !out.status.success() {
        bail!("could not {why}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}
