//! PHP versions: prebuilt or compiled.

use crate::{fetch, manifest, paths, service, vhost};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

fn dir(branch: &str) -> PathBuf {
    paths::at(format!("bin/php/php-{branch}"))
}

pub fn version(branch: &str) -> Option<String> {
    service::marker(&dir(branch))
}

pub fn installed() -> Vec<String> {
    manifest::PHP_BRANCHES.iter().filter(|b| version(b).is_some()).map(|b| b.to_string()).collect()
}

pub fn current() -> Option<String> {
    let link = std::fs::read_link(paths::at("bin/php/current")).ok()?;
    link.to_str()?.strip_prefix("php-").map(String::from)
}

/// Versions used by default or by sites.
pub fn needed() -> Result<Vec<String>> {
    let mut v: Vec<String> = current().into_iter().collect();
    v.extend(vhost::load()?.into_iter().filter_map(|h| h.php));
    v.sort();
    v.dedup();
    v.retain(|b| version(b).is_some());
    Ok(v)
}

fn timezone() -> String {
    std::fs::canonicalize("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str()?.split_once("/zoneinfo/").map(|(_, z)| z.to_string()))
        .unwrap_or_else(|| "UTC".into())
}

fn ca_bundle() -> Option<&'static str> {
    [
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/ca-bundle.pem",
        "/etc/ssl/cert.pem",
    ]
    .into_iter()
    .find(|p| Path::new(p).exists())
}

/// Write missing configs, keeping user edits.
pub fn write_config(branch: &str) -> Result<()> {
    let root = paths::root().display();
    let etc = paths::at(format!("etc/php/php-{branch}"));
    paths::mkdir(&etc.join("conf.d"))?;
    let ini = etc.join("php.ini");
    if !ini.exists() {
        let ca = ca_bundle()
            .map(|c| format!("openssl.cafile={c}\ncurl.cainfo={c}\n"))
            .unwrap_or_default();
        let text = format!(
            r#"; Yours to edit; linugon keeps it.
date.timezone={tz}
memory_limit=512M
upload_max_filesize=64M
post_max_size=64M
max_execution_time=300
display_errors=On
error_reporting=E_ALL & ~E_DEPRECATED
mysqli.default_socket={root}/run/mysql.sock
pdo_mysql.default_socket={root}/run/mysql.sock
{ca}"#,
            tz = timezone()
        );
        paths::write(&ini, &text)?;
    }
    let fpm = etc.join("php-fpm.conf");
    if !fpm.exists() {
        let text = format!(
            r#"; Yours to edit; linugon keeps it.
[global]
pid = {root}/run/php-{branch}.pid
error_log = {root}/logs/php/php-{branch}.log
daemonize = yes
[www]
listen = {root}/run/php-{branch}.sock
listen.mode = 0600
pm = dynamic
pm.max_children = 10
pm.start_servers = 2
pm.min_spare_servers = 1
pm.max_spare_servers = 3
catch_workers_output = yes
"#
        );
        paths::write(&fpm, &text)?;
    }
    Ok(())
}

/// Wrap the CLI so it finds php.ini.
fn finish(branch: &str, version: &str, prefix: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = paths::root().display();
    let text = format!(
        "#!/bin/sh\nexport PHPRC=\"{root}/etc/php/php-{branch}\"\n\
         export PHP_INI_SCAN_DIR=\"$PHPRC/conf.d\"\n\
         exec \"{root}/bin/php/php-{branch}/libexec/php\" \"$@\"\n"
    );
    let bin = prefix.join("bin/php");
    paths::write(&bin, &text)?;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(prefix.join(".linugon-version"), version)?;
    Ok(())
}

pub fn install_prebuilt(branch: &str) -> Result<()> {
    let b = manifest::PHP.iter().find(|b| b.branch == branch).context("unknown PHP version")?;
    let (cli, fpm) = b.sha256().context("no prebuilt PHP for this CPU; use --build-php")?;
    let stage = paths::at(format!("tmp/php-{branch}"));
    fetch::unpack(&fetch::download(&b.url("cli"), cli)?, &stage.join("libexec"), 0)?;
    fetch::unpack(&fetch::download(&b.url("fpm"), fpm)?, &stage.join("sbin"), 0)?;
    finish(branch, b.version, &stage)?;
    replace(&stage, &dir(branch))?;
    let _ = std::fs::remove_file(paths::at(format!("etc/php/php-{branch}/conf.d/opcache.ini")));
    write_config(branch)
}

/// Swap a finished directory into place.
pub fn replace(stage: &Path, dest: &Path) -> Result<()> {
    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    paths::mkdir(dest.parent().unwrap())?;
    std::fs::rename(stage, dest).with_context(|| format!("cannot create {}", dest.display()))
}

/// Latest release and tar.xz checksum.
fn latest(branch: &str) -> Result<(String, String)> {
    let url = format!("https://www.php.net/releases/index.php?json&version={branch}");
    let j: serde_json::Value = serde_json::from_str(&fetch::text(&url)?)?;
    let version = j["version"].as_str().context("unexpected answer from php.net")?.to_string();
    let file = format!("php-{version}.tar.xz");
    let sha = j["source"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["filename"] == file.as_str()))
        .and_then(|s| s["sha256"].as_str())
        .context("php.net lists no checksum")?;
    Ok((version.clone(), sha.to_string()))
}

/// Compile the newest release from php.net.
pub fn install_from_source(branch: &str) -> Result<String> {
    let (version, sha) = latest(branch)?;
    let archive = fetch::download(&format!("https://www.php.net/distributions/php-{version}.tar.xz"), &sha)?;
    let src = paths::at(format!("tmp/php-{version}-src"));
    let log = paths::at(format!("logs/build/php-{branch}.log"));
    let _ = std::fs::remove_file(&log);
    fetch::unpack(&archive, &src, 1)?;
    let prefix = dir(branch);
    let etc = paths::at(format!("etc/php/php-{branch}"));
    let args = [
        format!("--prefix={}", prefix.display()),
        format!("--with-config-file-path={}", etc.display()),
        format!("--with-config-file-scan-dir={}/conf.d", etc.display()),
    ];
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    args.extend([
        "--enable-fpm", "--with-mysqli=mysqlnd", "--with-pdo-mysql=mysqlnd", "--with-pdo-sqlite",
        "--with-sqlite3", "--with-openssl", "--with-curl", "--with-zlib", "--with-zip",
        "--enable-mbstring", "--enable-intl", "--enable-gd", "--with-freetype", "--with-jpeg",
        "--with-sodium", "--with-gmp", "--with-xsl", "--enable-bcmath", "--enable-exif",
        "--enable-pcntl", "--enable-sockets", "--enable-soap", "--with-pear=no",
    ]);
    fetch::step(&format!("Configuring PHP {version}"), &src, &log, "./configure", &args)?;
    fetch::step(&format!("Compiling PHP {version}"), &src, &log, "make", &[&fetch::jobs()])?;
    if prefix.exists() {
        std::fs::remove_dir_all(&prefix)?;
    }
    fetch::step(&format!("Installing PHP {version}"), &src, &log, "make", &["install"])?;
    paths::mkdir(&prefix.join("libexec"))?;
    std::fs::rename(prefix.join("bin/php"), prefix.join("libexec/php"))?;
    finish(branch, &version, &prefix)?;
    write_config(branch)?;
    // Built into PHP since 8.5.
    if branch != "8.5" {
        paths::write(&etc.join("conf.d/opcache.ini"), "zend_extension=opcache\n")?;
    }
    std::fs::remove_dir_all(&src)?;
    Ok(version)
}

pub fn list() -> String {
    let cur = current();
    manifest::PHP_BRANCHES
        .iter()
        .map(|b| match version(b) {
            Some(v) if cur.as_deref() == Some(b) => format!("\x1b[32m→ {b}\x1b[0m  {v}  (current)"),
            Some(v) => format!("  {b}  {v}"),
            None => format!("\x1b[2m  {b}  not installed\x1b[0m"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Make a version the default.
pub fn switch(branch: &str) -> Result<String> {
    let Some(v) = version(branch) else {
        bail!("PHP {branch} is not installed. Install it with: linugon php-version {branch}");
    };
    let running = service::Service::Php.pid().is_some();
    paths::ensure_layout()?;
    if running {
        service::start_fpm(branch)?;
    }
    paths::symlink(&format!("php-{branch}"), &paths::at("bin/php/current"))?;
    paths::symlink(&format!("php-{branch}.sock"), &paths::at("run/php.sock"))?;
    if running {
        service::stop_unused_fpm()?;
    }
    Ok(format!("PHP is now {v}"))
}

/// Accept "8.5", "8.5.8" or "php-8.5".
pub fn parse_branch(s: &str) -> Result<&'static str> {
    let s = s.trim_start_matches("php").trim_start_matches('-');
    let short: String = s.splitn(3, '.').take(2).collect::<Vec<_>>().join(".");
    manifest::PHP_BRANCHES.iter().find(|b| **b == short).copied().with_context(|| {
        format!("PHP {s} is not available. Choose from: {}", manifest::PHP_BRANCHES.join(", "))
    })
}
