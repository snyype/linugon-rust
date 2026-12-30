//! Updating linugon and its services.

use crate::{fetch, install, manifest, mysql, paths, php, picker, service::Service};
use anyhow::{bail, Context, Result};
use std::os::unix::process::CommandExt;

const REPO: &str = env!("CARGO_PKG_REPOSITORY");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHANGELOG: &str = "https://snyype.github.io/linugon-rust/changelog.html";

fn latest_tag() -> Result<String> {
    // Avoids the rate-limited API.
    let url = fetch::redirect(&format!("{REPO}/releases/latest")).context("cannot look up the latest release")?;
    let tag = url.rsplit_once("/tag/").context("no release has been published yet")?.1;
    Ok(tag.to_string())
}

pub fn run(services_only: bool, yes: bool) -> Result<()> {
    if services_only {
        return finish(yes);
    }
    let tag = latest_tag()?;
    if !install::newer(&tag, VERSION) {
        println!("linugon {VERSION} is the latest version");
        return finish(yes);
    }
    paths::ensure_layout()?;
    let name = format!("linugon-{}-linux.tar.gz", manifest::ARCH);
    let base = format!("{REPO}/releases/download/{tag}");
    let sums = fetch::text(&format!("{base}/SHA256SUMS"))?;
    let sha = sums
        .lines()
        .filter_map(|l| l.split_once("  "))
        .find(|(_, f)| *f == name)
        .map(|(s, _)| s)
        .with_context(|| format!("{tag} has no build for {}", manifest::ARCH))?;
    let archive = fetch::download(&format!("{base}/{name}"), sha)?;
    let stage = paths::at("tmp/update");
    fetch::unpack(&archive, &stage, 0)?;
    let exe = paths::at("bin/linugon");
    std::fs::rename(stage.join("linugon"), &exe)?;
    let _ = std::fs::remove_dir_all(stage);
    let _ = std::fs::remove_file(archive);
    println!("\x1b[32m✓\x1b[0m linugon {VERSION} → {}", tag.trim_start_matches('v'));

    // The new binary knows the new versions.
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["update", "--services"]);
    if yes {
        cmd.arg("--yes");
    }
    Err(cmd.exec()).context("cannot start the new version")
}

fn finish(yes: bool) -> Result<()> {
    let result = services(yes);
    println!("\nWhat's new: {CHANGELOG}#v{VERSION}");
    result
}

fn services(yes: bool) -> Result<()> {
    install::link_alias()?;
    let mut old = vec![];
    for s in Service::ALL {
        if s == Service::Php {
            for b in manifest::PHP {
                if let Some(v) = php::version(b.branch).filter(|v| install::newer(b.version, v)) {
                    println!("  PHP {v} → {}", b.version);
                    old.push(s);
                }
            }
        } else if s == Service::Mysql {
            for b in &manifest::MYSQL {
                if let Some(v) = mysql::version(b.branch).filter(|v| install::newer(b.version, v)) {
                    println!("  MySQL {v} → {}", b.version);
                    old.push(s);
                }
            }
        } else if let Some(v) = s.version().filter(|v| install::newer(install::target_version(s), v)) {
            println!("  {} {v} → {}", s.name(), install::target_version(s));
            old.push(s);
        }
    }
    old.dedup();
    if old.is_empty() {
        println!("All services are up to date");
        return Ok(());
    }
    if !yes {
        if !picker::interactive() {
            bail!("run again with --yes to update these services");
        }
        if !picker::confirm("Update these services now?", true)? {
            return Ok(());
        }
    }
    install::apply(&old, false)
}
