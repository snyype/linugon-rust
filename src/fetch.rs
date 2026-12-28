//! Downloads, archives and build steps.

use crate::paths;
use anyhow::{bail, Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub fn spinner(msg: impl Into<String>) -> ProgressBar {
    let msg = msg.into();
    if !std::io::stderr().is_terminal() {
        println!("  {msg}...");
    }
    let pb = ProgressBar::new_spinner();
    pb.set_style(ProgressStyle::with_template("  {spinner:.cyan} {msg} {elapsed:.dim}").unwrap());
    pb.set_message(msg);
    pb.enable_steady_tick(Duration::from_millis(100));
    pb
}

pub fn text(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--retry", "3", "--connect-timeout", "20", url])
        .output()
        .context("curl is required")?;
    if !out.status.success() {
        bail!("download failed: {url}\n{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8(out.stdout)?)
}

/// Where an address redirects to.
pub fn redirect(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args(["-fsSI", "--proto", "=https", "--retry", "3", "--connect-timeout", "20"])
        .args(["-o", "/dev/null", "-w", "%{redirect_url}", url])
        .output()
        .context("curl is required")?;
    if !out.status.success() {
        bail!("request failed: {url}\n{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8(out.stdout)?)
}

fn sha256(p: &Path) -> Result<String> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Download into cache/, verifying the checksum.
pub fn download(url: &str, want: &str) -> Result<PathBuf> {
    let name = url.rsplit('/').next().unwrap();
    let dest = paths::at("cache").join(name);
    if dest.exists() && sha256(&dest)? == want {
        return Ok(dest);
    }
    let part = paths::at("cache").join(format!("{name}.part"));
    let pb = spinner(format!("Downloading {name}"));
    let mut child = Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--retry", "3", "--connect-timeout", "20", "-o"])
        .arg(&part)
        .arg(url)
        .stderr(Stdio::piped())
        .spawn()
        .context("curl is required")?;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        let mb = part.metadata().map(|m| m.len()).unwrap_or(0) as f64 / 1e6;
        pb.set_message(format!("Downloading {name}  {mb:.1} MB"));
        std::thread::sleep(Duration::from_millis(150));
    };
    pb.finish_and_clear();
    if !status.success() {
        let mut err = String::new();
        child.stderr.take().unwrap().read_to_string(&mut err).ok();
        bail!("download failed: {url}\n{}", err.trim());
    }
    let got = sha256(&part)?;
    if got != want {
        let _ = std::fs::remove_file(&part);
        bail!("checksum mismatch for {name}\n  expected {want}\n  got      {got}");
    }
    std::fs::rename(&part, &dest)?;
    Ok(dest)
}

/// Unpack an archive into a fresh directory.
pub fn unpack(archive: &Path, dest: &Path, strip: u8) -> Result<()> {
    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    paths::mkdir(dest)?;
    let ok = Command::new("tar")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(dest)
        .args([&format!("--strip-components={strip}"), "--no-same-owner"])
        .status()
        .context("tar is required")?
        .success();
    if !ok {
        bail!("cannot unpack {}", archive.display());
    }
    Ok(())
}

/// Run a build step, logging output.
pub fn step(label: &str, dir: &Path, log: &Path, cmd: &str, args: &[&str]) -> Result<()> {
    let pb = spinner(label);
    let out = File::options().create(true).append(true).open(log)?;
    let status = Command::new(cmd)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .status()
        .with_context(|| format!("cannot run {cmd}"))?;
    pb.finish_and_clear();
    if !status.success() {
        bail!("{label} failed. Last lines of {}:\n{}", log.display(), tail(log, 15));
    }
    Ok(())
}

pub fn tail(p: &Path, lines: usize) -> String {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = File::open(p) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let s = String::from_utf8_lossy(&buf);
    let all: Vec<&str> = s.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

pub fn jobs() -> String {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    format!("-j{n}")
}
