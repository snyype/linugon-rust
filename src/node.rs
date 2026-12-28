//! Node.js versions, in the style of nvm.

use crate::{fetch, paths, php, service};
use anyhow::{bail, Context, Result};
use serde_json::Value;

type Version = (u64, u64, u64);

fn parse(s: &str) -> Option<Version> {
    let mut p = s.trim_start_matches("node-").trim_start_matches('v').split('.').map(|x| x.parse().ok());
    let v = (p.next()??, p.next()??, p.next()??);
    p.next().is_none().then_some(v)
}

fn show(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// Does version match "21" or "21.3"?
fn matches(v: Version, want: &str) -> bool {
    let s = show(v);
    s == want || s.starts_with(&format!("{want}."))
}

pub fn installed() -> Vec<Version> {
    let mut v: Vec<Version> = std::fs::read_dir(paths::at("bin/node"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| service::marker(&e.path()).is_some())
        .filter_map(|e| parse(e.file_name().to_str()?))
        .collect();
    v.sort();
    v
}

pub fn installed_names() -> Vec<String> {
    installed().into_iter().rev().map(show).collect()
}

pub fn current() -> Option<String> {
    let l = std::fs::read_link(paths::at("bin/node/current")).ok()?;
    parse(l.to_str()?).map(show)
}

fn index() -> Result<Vec<Value>> {
    Ok(serde_json::from_str(&fetch::text("https://nodejs.org/dist/index.json")?)?)
}

/// Newest release matching the request.
fn resolve(index: &[Value], want: &str) -> Option<String> {
    index
        .iter()
        .filter_map(|r| Some((parse(r["version"].as_str()?)?, r["lts"].is_string())))
        .filter(|(v, lts)| match want {
            "lts" => *lts,
            "latest" => true,
            w => matches(*v, w),
        })
        .map(|(v, _)| v)
        .max()
        .map(show)
}

fn check(want: &str) -> Result<String> {
    let w = want.trim().trim_start_matches('v').to_ascii_lowercase();
    let numeric = w.split('.').count() <= 3 && w.split('.').all(|p| p.parse::<u32>().is_ok());
    if !numeric && w != "lts" && w != "latest" {
        bail!("\"{want}\" is not a Node version. Try 20, 21.3, 21.3.0, lts or latest");
    }
    Ok(w)
}

/// Install if missing; returns the exact version.
pub fn install(want: &str) -> Result<String> {
    let want = check(want)?;
    let v = resolve(&index()?, &want).with_context(|| format!("no Node release matches {want}"))?;
    let dest = paths::at(format!("bin/node/node-{v}"));
    if service::marker(&dest).is_some() {
        return Ok(v);
    }
    let arch = match crate::manifest::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        a => bail!("no Node builds for {a}"),
    };
    let name = format!("node-v{v}-linux-{arch}.tar.xz");
    let base = format!("https://nodejs.org/dist/v{v}");
    let sums = fetch::text(&format!("{base}/SHASUMS256.txt"))?;
    let sha = sums
        .lines()
        .filter_map(|l| l.split_once("  "))
        .find(|(_, f)| *f == name)
        .map(|(s, _)| s)
        .with_context(|| format!("Node {v} has no Linux {arch} build"))?;
    let archive = fetch::download(&format!("{base}/{name}"), sha)?;
    let stage = paths::at(format!("tmp/node-{v}"));
    fetch::unpack(&archive, &stage, 1)?;
    std::fs::write(stage.join(".linugon-version"), &v)?;
    php::replace(&stage, &dest)?;
    let _ = std::fs::remove_file(archive);
    Ok(v)
}

pub fn switch(version: &str) -> Result<String> {
    paths::symlink(&format!("node-{version}"), &paths::at("bin/node/current"))?;
    Ok(format!("Node is now {version}"))
}

/// Switch, installing first when needed.
pub fn use_version(want: &str) -> Result<String> {
    let w = check(want)?;
    paths::ensure_layout()?;
    let v = match installed().into_iter().filter(|v| matches(*v, &w)).max() {
        Some(v) => show(v),
        None => install(&w)?,
    };
    switch(&v)
}

pub fn list() -> String {
    let cur = current();
    let rows: Vec<String> = installed_names()
        .into_iter()
        .map(|v| {
            if cur.as_deref() == Some(&v) { format!("\x1b[32m→ {v}\x1b[0m  (current)") } else { format!("  {v}") }
        })
        .collect();
    if rows.is_empty() {
        return "No Node versions installed. Try: linugon node-version lts".into();
    }
    rows.join("\n")
}

/// Newest release of each recent major.
pub fn list_remote() -> Result<String> {
    let mut seen = vec![];
    let mut out = vec![];
    for r in index()? {
        let Some(v) = r["version"].as_str().and_then(parse) else { continue };
        if seen.contains(&v.0) {
            continue;
        }
        seen.push(v.0);
        let lts = r["lts"].as_str().map(|l| format!("  LTS {l}")).unwrap_or_default();
        out.push(format!("  {}{lts}", show(v)));
        if out.len() == 15 {
            break;
        }
    }
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolving() {
        let i = vec![
            json!({"version":"v27.0.0-alpha.0","lts":false}),
            json!({"version":"v25.1.0","lts":false}),
            json!({"version":"v24.9.1","lts":"Krypton"}),
            json!({"version":"v21.30.0","lts":false}),
            json!({"version":"v21.3.0","lts":false}),
        ];
        assert_eq!(resolve(&i, "lts").unwrap(), "24.9.1");
        assert_eq!(resolve(&i, "latest").unwrap(), "25.1.0");
        assert_eq!(resolve(&i, "21.3").unwrap(), "21.3.0");
        assert_eq!(resolve(&i, "21").unwrap(), "21.30.0");
        assert!(resolve(&i, "2").is_none());
    }

    #[test]
    fn requests() {
        assert_eq!(check("v21.3").unwrap(), "21.3");
        for bad in ["", "../x", "21.", "1.2.3.4", "abc"] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }
}
