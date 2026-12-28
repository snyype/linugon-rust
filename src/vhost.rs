//! Virtual hosts, stored in etc/vhosts.toml.

use crate::privilege::{self, Auth};
use crate::{config::Config, paths, php, service};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Vhost {
    pub domain: String,
    /// Document root.
    pub root: String,
    /// PHP branch; default when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    vhost: Vec<Vhost>,
}

const HOSTS: &str = "/etc/hosts";

fn file() -> std::path::PathBuf {
    paths::at("etc/vhosts.toml")
}

pub fn load() -> Result<Vec<Vhost>> {
    match std::fs::read_to_string(file()) {
        Ok(s) => {
            let f: File = toml::from_str(&s).with_context(|| format!("invalid {}", file().display()))?;
            Ok(f.vhost)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", file().display())),
    }
}

fn save(vhost: Vec<Vhost>) -> Result<()> {
    paths::write(&file(), &toml::to_string(&File { vhost })?)
}

pub fn check_domain(d: &str) -> Result<String> {
    let d = d.trim().to_ascii_lowercase();
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if d.len() > 253 || d == "localhost" || !d.split('.').all(label) {
        bail!("\"{d}\" is not a valid domain. Use something like my-app.test");
    }
    Ok(d)
}

/// Frameworks like Laravel serve from public/.
pub fn document_root(dir: &Path) -> Result<String> {
    let dir = dir
        .canonicalize()
        .with_context(|| format!("folder not found: {}", dir.display()))?;
    if !dir.is_dir() {
        bail!("{} is not a folder", dir.display());
    }
    let public = dir.join("public");
    let root = if public.join("index.php").is_file() { public } else { dir };
    let s = root.to_str().context("the path is not valid UTF-8")?;
    // Special in web server configs.
    if s.contains(['"', '\\', '$', '%', '\n', '\r']) {
        bail!("the path contains a character web servers cannot use: {s}");
    }
    Ok(s.to_string())
}

/// Addresses a name has in hosts-file text.
fn hosts_entries(text: &str, domain: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split('#').next()?.split_whitespace();
            let ip = w.next()?;
            w.any(|n| n.eq_ignore_ascii_case(domain)).then(|| ip.to_string())
        })
        .collect()
}

fn hosts_line(domain: &str) -> String {
    format!("127.0.0.1 {domain} # linugon")
}

/// Does /etc/hosts still need this domain?
fn needs_hosts(domain: &str) -> Result<bool> {
    if domain.ends_with(".localhost") {
        return Ok(false);
    }
    let found = hosts_entries(&std::fs::read_to_string(HOSTS).unwrap_or_default(), domain);
    if found.iter().any(|ip| ip.starts_with("127.")) {
        return Ok(false);
    }
    if let Some(ip) = found.iter().find(|ip| *ip != "::1") {
        bail!("{HOSTS} already points {domain} at {ip}; remove that line first");
    }
    Ok(true)
}

fn add_to_hosts(domain: &str, auth: &Auth) -> Result<()> {
    if !needs_hosts(domain)? {
        return Ok(());
    }
    // The file may lack a newline.
    privilege::run(
        &format!("add {domain} to {HOSTS}"),
        r#"[ -z "$(tail -c1 /etc/hosts)" ] || echo >> /etc/hosts; printf '%s\n' "$1" >> /etc/hosts"#,
        &[&hosts_line(domain)],
        auth,
    )
}

/// Check a new site; true needs root.
pub fn check_new(path: &Path, domain: &str) -> Result<bool> {
    let domain = check_domain(domain)?;
    refuse_local(&domain)?;
    document_root(path)?;
    if let Some(v) = load()?.into_iter().find(|v| v.domain == domain) {
        bail!("{domain} is already used by {}", paths::pretty(Path::new(&v.root)));
    }
    needs_hosts(&domain)
}

/// Network discovery owns .local names.
fn refuse_local(domain: &str) -> Result<()> {
    if domain.ends_with(".local") {
        bail!(".local is used for network discovery and often fails; use .test or .localhost");
    }
    Ok(())
}

/// Remove only lines Linugon added.
pub fn remove_from_hosts(domains: &[String], auth: &Auth) -> Result<()> {
    let text = std::fs::read_to_string(HOSTS).unwrap_or_default();
    let ours: Vec<String> = domains
        .iter()
        .map(|d| hosts_line(d))
        .filter(|l| text.lines().any(|t| t == l))
        .collect();
    if ours.is_empty() {
        return Ok(());
    }
    // Rewriting in place keeps bind mounts working.
    privilege::run(
        &format!("remove {} from {HOSTS}", domains.join(", ")),
        r#"set -e; t=$(mktemp); trap 'rm -f "$t"' EXIT; printf '%s\n' "$@" > "$t.p"; grep -vxFf "$t.p" /etc/hosts > "$t"; rm -f "$t.p"; [ -s "$t" ]; cat "$t" > /etc/hosts"#,
        &ours.iter().map(String::as_str).collect::<Vec<_>>(),
        auth,
    )
}

/// Add or update a site.
pub fn add(path: &str, domain: &str, php: Option<String>, auth: &Auth) -> Result<String> {
    let domain = check_domain(domain)?;
    refuse_local(&domain)?;
    let root = document_root(&paths::expand(path))?;
    if let Some(b) = &php {
        if !php::installed().contains(b) {
            bail!("PHP {b} is not installed. Installed: {}", php::installed().join(", "));
        }
    }
    let silent = matches!(auth, Auth::Cached | Auth::Password(_));
    if silent {
        add_to_hosts(&domain, auth)?;
    }
    let before = load()?;
    let mut list = before.clone();
    list.retain(|v| v.domain != domain);
    let verb = if list.len() < before.len() { "Updated" } else { "Added" };
    list.push(Vhost { domain: domain.clone(), root: root.clone(), php });
    list.sort_by(|a, b| a.domain.cmp(&b.domain));
    save(list)?;
    if let Err(e) = service::reload_web() {
        // A broken site would block startup.
        save(before)?;
        let _ = service::reload_web();
        return Err(e.context("the site was not added"));
    }
    let mut out = format!("{verb} {domain} → {}", paths::pretty(Path::new(&root)));
    if !silent {
        if let Err(e) = add_to_hosts(&domain, auth) {
            out += &format!("\n  Warning: {e:#}\n  Add this line to {HOSTS} yourself:\n    127.0.0.1 {domain}");
        }
    }
    let cfg = Config::load()?;
    out += &format!("\n  {}", service::site_url(&cfg, &domain));
    if cfg.web().pid().is_none() {
        out += "\n  The web server is not running. Start it with: linugon start";
    }
    Ok(out)
}

pub fn remove(domain: &str, auth: &Auth) -> Result<()> {
    let domain = check_domain(domain)?;
    let mut list = load()?;
    let n = list.len();
    list.retain(|v| v.domain != domain);
    if list.len() == n {
        bail!("no vhost named {domain}. See: linugon vhosts");
    }
    save(list)?;
    service::reload_web()?;
    println!("\x1b[32m✓\x1b[0m Removed {domain} (your project files were not touched)");
    if let Err(e) = remove_from_hosts(&[domain], auth) {
        println!("\x1b[33m!\x1b[0m {e:#}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains() {
        assert_eq!(check_domain("My-App.test").unwrap(), "my-app.test");
        for bad in ["", "a b", "x;y.test", "-a.test", "a..b", "localhost", "a.test\n", "$(id).test"] {
            assert_eq!(check_domain(bad).is_err(), bad != "a.test\n", "{bad:?}");
        }
    }

    #[test]
    fn local_is_refused() {
        assert!(refuse_local("app.local").is_err());
        assert!(refuse_local("app.localhost").is_ok());
        assert!(refuse_local("local.test").is_ok());
    }

    #[test]
    fn hosts_lookup() {
        let t = "127.0.0.1 localhost\n10.0.0.5  api.test www.api.test # x\n# 1.2.3.4 off.test\n";
        assert_eq!(hosts_entries(t, "www.api.test"), ["10.0.0.5"]);
        assert!(hosts_entries(t, "off.test").is_empty());
        assert!(hosts_entries(t, "pi.test").is_empty());
    }

    #[test]
    fn laravel_public_dir() {
        let d = std::env::temp_dir().join(format!("linugon-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join("public")).unwrap();
        assert!(!document_root(&d).unwrap().ends_with("/public"));
        std::fs::write(d.join("public/index.php"), "").unwrap();
        assert!(document_root(&d).unwrap().ends_with("/public"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
