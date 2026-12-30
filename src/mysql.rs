//! MySQL versions, each with its own databases.

use crate::{conf, config::Config, manifest, paths, service};
use anyhow::{bail, Context, Result};
use service::Service;
use std::path::PathBuf;

/// MySQL 8.4 predates versioned folder names.
fn folder(branch: &str) -> String {
    if branch == "8.4" { "mysql".into() } else { format!("mysql-{branch}") }
}

pub fn dir(branch: &str) -> PathBuf {
    paths::at("bin").join(folder(branch))
}

/// Upgraded data cannot return to older versions.
pub fn data(branch: &str) -> PathBuf {
    paths::at("data").join(folder(branch))
}

pub fn version(branch: &str) -> Option<String> {
    service::marker(&dir(branch))
}

pub fn installed() -> Vec<String> {
    manifest::MYSQL.iter().filter(|b| version(b.branch).is_some()).map(|b| b.branch.to_string()).collect()
}

/// The selected version, installed or not.
pub fn current() -> String {
    Config::load().unwrap_or_default().mysql_version
}

pub fn build(branch: &str) -> Result<&'static manifest::MysqlBuild> {
    manifest::MYSQL.iter().find(|b| b.branch == branch).with_context(|| {
        let all: Vec<_> = manifest::MYSQL.iter().map(|b| b.branch).collect();
        format!("MySQL {branch} is not available. Choose from: {}", all.join(", "))
    })
}

/// Accept "9.7", "9.7.4.1" or "mysql-9.7".
pub fn parse_branch(s: &str) -> Result<&'static str> {
    let s = s.trim_start_matches("mysql").trim_start_matches('-');
    let short: String = s.splitn(3, '.').take(2).collect::<Vec<_>>().join(".");
    Ok(build(&short)?.branch)
}

pub fn list() -> String {
    let cur = current();
    manifest::MYSQL
        .iter()
        .map(|b| match version(b.branch) {
            Some(v) if cur == b.branch => format!("\x1b[32m→ {}\x1b[0m  {v}  (current)", b.branch),
            Some(v) => format!("  {}  {v}", b.branch),
            None => format!("\x1b[2m  {}  not installed\x1b[0m", b.branch),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn select(branch: &str) -> Result<()> {
    let mut cfg = Config::load()?;
    cfg.mysql_version = branch.into();
    cfg.save()?;
    conf::write_all(&cfg)
}

fn go_back(old: &str, running: bool) -> Result<()> {
    service::stop(Service::Mysql)?;
    select(old)?;
    if running {
        service::wait_ports_free(Service::Mysql, &Config::load()?);
        service::start(Service::Mysql)?;
    }
    Ok(())
}

/// Change version, going back on failure.
pub fn switch(branch: &str) -> Result<String> {
    let Some(v) = version(branch) else {
        bail!("MySQL {branch} is not installed. Install it with: linugon mysql-version {branch}");
    };
    let old = Config::load()?.mysql_version;
    if old == branch {
        return Ok(format!("MySQL is now {v}"));
    }
    let running = Service::Mysql.pid().is_some();
    if running {
        service::stop(Service::Mysql)?;
    }
    let result = select(branch).and_then(|_| if running { service::start(Service::Mysql).map(drop) } else { Ok(()) });
    if let Err(e) = result {
        return Err(match go_back(&old, running) {
            Ok(()) => e.context(format!("MySQL stays on {old}")),
            Err(again) => e.context(format!("MySQL {old} did not come back: {again:#}\nFirst problem")),
        });
    }
    Ok(format!("MySQL is now {v}, with its own databases in {}", paths::pretty(&data(branch))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        for ok in ["9.7", "9.7.4.1", "mysql-9.7"] {
            assert_eq!(parse_branch(ok).unwrap(), "9.7");
        }
        for bad in ["", "9", "8.0", "../x"] {
            assert!(parse_branch(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn existing_installs_keep_their_folders() {
        assert!(dir("8.4").ends_with("bin/mysql"));
        assert!(data("8.4").ends_with("data/mysql"));
        assert!(data("9.7").ends_with("data/mysql-9.7"));
    }

    #[test]
    fn old_settings_mean_default() {
        let c: Config = toml::from_str("mysql_port = 3307").unwrap();
        assert_eq!(c.mysql_version, manifest::MYSQL_DEFAULT);
    }
}
