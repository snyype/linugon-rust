//! Running single steps as root.

use anyhow::{bail, Context, Result};
use std::io::IsTerminal;
use std::process::Command;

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

/// Run a script; pass values as args.
pub fn run(why: &str, script: &str, args: &[&str], gui: bool) -> Result<()> {
    let tty = std::io::stdin().is_terminal();
    let sudo = which("sudo").or_else(|| which("doas"));
    let pkexec = which("pkexec");
    let mut cmd = match (gui || !tty, pkexec, sudo) {
        (true, Some(p), _) => Command::new(p),
        (_, _, Some(s)) => Command::new(s),
        (_, Some(p), _) => Command::new(p),
        _ => bail!("need sudo, doas or pkexec to {why}"),
    };
    println!("  Administrator access is needed to {why}.");
    let script = format!("PATH=$PATH:/usr/sbin:/sbin; {script}");
    let ok = cmd
        .args(["/bin/sh", "-c", &script, "linugon"])
        .args(args)
        .status()
        .context("cannot ask for administrator access")?
        .success();
    if !ok {
        bail!("could not {why}: access was refused or the command failed");
    }
    Ok(())
}
