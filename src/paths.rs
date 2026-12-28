//! Where everything lives.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub fn user_home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME is not set"))
}

pub fn root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| match std::env::var_os("LINUGON_HOME") {
        Some(p) if !p.is_empty() => std::path::absolute(&p).unwrap_or_else(|_| p.into()),
        _ => user_home().join("linugon"),
    })
}

pub fn at(rel: impl AsRef<Path>) -> PathBuf {
    root().join(rel)
}

pub fn logs() -> PathBuf {
    at("logs")
}

/// Create the directory skeleton.
pub fn ensure_layout() -> Result<()> {
    for d in [
        "bin/php", "bin/node", "data", "www", "run", "cache", "tmp/nginx",
        "etc/apache/custom", "etc/apache/vhosts", "etc/nginx/custom", "etc/nginx/vhosts",
        "etc/mysql/custom", "etc/redis/custom", "etc/php",
        "logs/apache", "logs/nginx", "logs/php", "logs/mysql", "logs/redis", "logs/build",
    ] {
        mkdir(&at(d))?;
    }
    Ok(())
}

pub fn mkdir(p: &Path) -> Result<()> {
    std::fs::create_dir_all(p).with_context(|| format!("cannot create {}", p.display()))
}

pub fn write(p: &Path, text: &str) -> Result<()> {
    if let Some(d) = p.parent() {
        mkdir(d)?;
    }
    if std::fs::read_to_string(p).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::write(p, text).with_context(|| format!("cannot write {}", p.display()))
}

/// Atomically point `link` at `target`.
pub fn symlink(target: &str, link: &Path) -> Result<()> {
    let tmp = link.with_extension("linugon-new");
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(target, &tmp)?;
    std::fs::rename(&tmp, link).with_context(|| format!("cannot link {}", link.display()))
}

/// Expand a leading ~ in quoted arguments.
pub fn expand(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => user_home().join(rest),
        None if p == "~" => user_home(),
        None => PathBuf::from(p),
    }
}

/// A home-relative path for display.
pub fn pretty(p: &Path) -> String {
    match p.strip_prefix(user_home()) {
        Ok(r) if !r.as_os_str().is_empty() => format!("~/{}", r.display()),
        _ => p.display().to_string(),
    }
}
