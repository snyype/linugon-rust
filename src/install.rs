//! Installing and uninstalling services.

use crate::picker::{self, Item};
use crate::service::{self, Service};
use crate::{conf, config::Config, fetch, manifest, mysql, node, paths, php, privilege, vhost};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PATH_MARK: &str = "# linugon";

fn heading(s: &str) {
    println!("\n\x1b[1;36m{s}\x1b[0m");
}

fn has_header(h: &str) -> bool {
    use std::io::Write;
    let child = Command::new("cc")
        .args(["-E", "-x", "c", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut c) = child else { return false };
    let _ = c.stdin.take().unwrap().write_all(format!("#include <stddef.h>\n#include <stdio.h>\n#include <{h}>\n").as_bytes());
    c.wait().is_ok_and(|s| s.success())
}

/// Find a system library by prefix.
fn system_lib(prefix: &str) -> Option<PathBuf> {
    let ld = privilege::which("ldconfig")?;
    let out = Command::new(ld).arg("-p").output().ok()?;
    let want = if manifest::ARCH == "x86_64" { "x86-64" } else { "AArch64" };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(want))
        .find(|l| l.trim_start().starts_with(prefix))
        .and_then(|l| l.split("=> ").nth(1))
        .map(PathBuf::from)
}

/// What the selected services still lack.
fn missing(services: &[Service], build_php: bool) -> Vec<String> {
    let mut m = vec![];
    let mut cmd = |c: &str| {
        if privilege::which(c).is_none() {
            m.push(c.to_string());
        }
    };
    for c in ["curl", "tar", "xz", "gzip"] {
        cmd(c);
    }
    let web = services.iter().any(|s| s.is_web());
    let compile = web || build_php || services.contains(&Service::Redis);
    if compile {
        for c in ["cc", "c++", "make", "perl"] {
            cmd(c);
        }
    }
    if web {
        cmd("setcap");
        cmd("pcre2-config");
    }
    if build_php {
        cmd("pkg-config");
    }
    let mut headers = vec![];
    if web {
        headers.extend(["openssl/ssl.h", "zlib.h", "expat.h"]);
    }
    if build_php {
        headers.extend([
            "curl/curl.h", "oniguruma.h", "sqlite3.h", "zip.h", "unicode/utypes.h", "png.h",
            "jpeglib.h", "sodium.h", "gmp.h",
        ]);
    }
    m.extend(headers.into_iter().filter(|h| !has_header(h)).map(String::from));
    if build_php {
        for p in ["libxml-2.0", "libxslt", "freetype2"] {
            let ok = Command::new("pkg-config").args(["--exists", p]).status().is_ok_and(|s| s.success());
            if !ok {
                m.push(p.into());
            }
        }
    }
    if services.contains(&Service::Mysql) {
        for l in ["libaio.so.1", "libnuma.so.1", "libncurses"] {
            if system_lib(l).is_none() {
                m.push(l.into());
            }
        }
    }
    m
}

fn install_packages(build_php: bool) -> Result<()> {
    let (tool, script, base, extra) = if privilege::which("pacman").is_some() {
        (
            "pacman",
            r#"exec pacman -S --needed --noconfirm "$@""#,
            "base-devel curl tar xz gzip perl openssl pcre2 zlib expat libcap libaio numactl ncurses",
            "pkgconf libxml2 oniguruma sqlite libzip icu libpng libjpeg-turbo freetype2 libsodium gmp libxslt",
        )
    } else if privilege::which("apt-get").is_some() {
        (
            "apt",
            r#"export DEBIAN_FRONTEND=noninteractive; apt-get update && exec apt-get install -y "$@""#,
            "build-essential curl tar xz-utils gzip perl ca-certificates libssl-dev libpcre2-dev zlib1g-dev libexpat1-dev libcap2-bin libaio-dev libnuma1 libncurses6",
            "pkg-config libxml2-dev libcurl4-openssl-dev libonig-dev libsqlite3-dev libzip-dev libicu-dev libpng-dev libjpeg-dev libfreetype-dev libsodium-dev libgmp-dev libxslt1-dev",
        )
    } else if privilege::which("dnf").is_some() {
        (
            "dnf",
            r#"exec dnf install -y "$@""#,
            "gcc gcc-c++ make curl tar xz gzip perl openssl-devel pcre2-devel zlib-devel expat-devel libcap libaio numactl-libs ncurses-libs",
            "pkgconf-pkg-config libxml2-devel libcurl-devel oniguruma-devel sqlite-devel libzip-devel libicu-devel libpng-devel libjpeg-turbo-devel freetype-devel libsodium-devel gmp-devel libxslt-devel",
        )
    } else if privilege::which("zypper").is_some() {
        (
            "zypper",
            r#"exec zypper --non-interactive install "$@""#,
            "gcc gcc-c++ make curl tar xz gzip perl libopenssl-devel pcre2-devel zlib-devel libexpat-devel libcap-progs libaio1 libnuma1 libncurses6",
            "pkg-config libxml2-devel libcurl-devel oniguruma-devel sqlite3-devel libzip-devel libicu-devel libpng16-devel libjpeg8-devel freetype2-devel libsodium-devel gmp-devel libxslt-devel",
        )
    } else {
        bail!("no supported package manager found (pacman, apt, dnf, zypper)");
    };
    let mut pkgs: Vec<&str> = base.split(' ').collect();
    if build_php {
        pkgs.extend(extra.split(' '));
    }
    println!("  Packages: {}", pkgs.join(" "));
    privilege::run(&format!("install them with {tool}"), script, &pkgs, &privilege::Auth::Terminal)
}

fn ensure_deps(services: &[Service], build_php: bool) -> Result<()> {
    let m = missing(services, build_php);
    if m.is_empty() {
        println!("  \x1b[32m✓\x1b[0m System requirements are present");
        return Ok(());
    }
    println!("  Missing: {}", m.join(", "));
    install_packages(build_php)?;
    let m = missing(services, build_php);
    if !m.is_empty() {
        bail!("still missing after installing packages: {}", m.join(", "));
    }
    Ok(())
}

fn mark(svc: Service, version: &str) -> Result<()> {
    std::fs::write(paths::at("bin").join(svc.key()).join(".linugon-version"), version)?;
    Ok(())
}

/// Unpack sources and start a fresh log.
fn sources(svc: Service, a: &manifest::Archive) -> Result<(PathBuf, PathBuf)> {
    let src = paths::at(format!("tmp/{}-src", svc.key()));
    let log = paths::at(format!("logs/build/{}.log", svc.key()));
    let _ = std::fs::remove_file(&log);
    fetch::unpack(&fetch::download(a.url, a.sha256)?, &src, 1)?;
    Ok((src, log))
}

fn build(svc: Service, src: &Path, log: &Path, configure: &[String]) -> Result<()> {
    let n = svc.name();
    let prefix = paths::at("bin").join(svc.key());
    if !configure.is_empty() {
        let args: Vec<&str> = configure.iter().map(String::as_str).collect();
        fetch::step(&format!("Configuring {n}"), src, log, "./configure", &args)?;
    }
    fetch::step(&format!("Compiling {n}"), src, log, "make", &[&fetch::jobs()])?;
    if prefix.exists() {
        std::fs::remove_dir_all(&prefix)?;
    }
    let to = format!("PREFIX={}", prefix.display());
    let args: &[&str] = if svc == Service::Redis { &["install", &to] } else { &["install"] };
    fetch::step(&format!("Installing {n}"), src, log, "make", args)?;
    std::fs::remove_dir_all(src)?;
    Ok(())
}

fn apache() -> Result<()> {
    let (src, log) = sources(Service::Apache, &manifest::APACHE)?;
    for (a, name) in [(&manifest::APR, "apr"), (&manifest::APR_UTIL, "apr-util")] {
        fetch::unpack(&fetch::download(a.url, a.sha256)?, &src.join("srclib").join(name), 1)?;
    }
    let mut args = vec![format!("--prefix={}", paths::at("bin/apache").display())];
    args.extend(
        ["--with-included-apr", "--enable-so", "--enable-ssl", "--enable-rewrite",
         "--enable-mods-shared=most", "--with-mpm=event", "--enable-mpms-shared=event"]
        .map(String::from),
    );
    build(Service::Apache, &src, &log, &args)
}

fn nginx() -> Result<()> {
    let (src, log) = sources(Service::Nginx, &manifest::NGINX)?;
    let mut args = vec![format!("--prefix={}", paths::at("bin/nginx").display())];
    args.extend(
        ["--with-http_ssl_module", "--with-http_v2_module", "--with-http_realip_module",
         "--with-http_gzip_static_module", "--with-http_stub_status_module", "--with-threads"]
        .map(String::from),
    );
    build(Service::Nginx, &src, &log, &args)
}

fn redis() -> Result<()> {
    let (src, log) = sources(Service::Redis, &manifest::REDIS)?;
    // The top-level Makefile adds heavy modules.
    build(Service::Redis, &src.join("src"), &log, &[])?;
    std::fs::remove_dir_all(src)?;
    paths::mkdir(&paths::at("data/redis"))
}

/// Give MySQL the library names it expects.
fn mysql_libs(dir: &Path) -> Result<()> {
    let private = dir.join("lib/private");
    paths::mkdir(&private)?;
    for (name, prefix) in [("libaio.so.1", "libaio.so.1"), ("libncurses.so.6", "libncurses")] {
        let exact = system_lib(&format!("{name} ")).is_some();
        if exact || private.join(name).exists() {
            continue;
        }
        if let Some(lib) = system_lib(prefix) {
            std::os::unix::fs::symlink(lib, private.join(name))?;
        }
    }
    Ok(())
}

/// Install a version, keeping any existing databases.
pub fn mysql_branch(branch: &str) -> Result<()> {
    let b = mysql::build(branch)?;
    let (dir, data) = (mysql::dir(branch), mysql::data(branch));
    let sha = b.sha256().context("MySQL has no build for this CPU")?;
    let archive = fetch::download(&b.url(), sha)?;
    let stage = paths::at("tmp/mysql-stage");
    let pb = fetch::spinner(format!("Unpacking MySQL {}", b.version));
    fetch::unpack(&archive, &stage, 1)?;
    mysql_libs(&stage)?;
    php::replace(&stage, &dir)?;
    pb.finish_and_clear();

    conf::write_all(&Config::load()?)?;
    if data.read_dir().is_ok_and(|mut d| d.next().is_some()) {
        println!("  Keeping the databases in {}", paths::pretty(&data));
    } else {
        mysql_data(&dir, &data)?;
    }
    std::fs::write(dir.join(".linugon-version"), b.version)?;
    println!("  \x1b[32m✓\x1b[0m MySQL {}", b.version);
    Ok(())
}

/// Create empty databases in an empty folder.
fn mysql_data(dir: &Path, data: &Path) -> Result<()> {
    paths::mkdir(data)?;
    let r = fetch::step(
        "Creating the MySQL data directory",
        paths::root(),
        &paths::at("logs/build/mysql.log"),
        &dir.join("bin/mysqld").display().to_string(),
        // my.cnf may describe another, running version.
        &[
            &format!("--defaults-file={}", paths::at("etc/mysql/my.cnf").display()),
            &format!("--basedir={}", dir.display()),
            &format!("--datadir={}", data.display()),
            &format!("--pid-file={}", paths::at("tmp/mysql-init.pid").display()),
            "--initialize-insecure",
        ],
    );
    if r.is_err() {
        // Half-made databases would look like real ones.
        let _ = std::fs::remove_dir_all(data);
    }
    r.with_context(|| format!("details: {}", fetch::tail(&Service::Mysql.main_log(), 8)))
}

/// Update installed versions and the selected one.
fn install_mysql() -> Result<()> {
    let cur = mysql::current();
    for b in &manifest::MYSQL {
        match mysql::version(b.branch) {
            Some(v) if v == b.version => println!("  \x1b[32m✓\x1b[0m MySQL {v} is up to date"),
            None if b.branch != cur => {}
            _ => mysql_branch(b.branch)?,
        }
    }
    Ok(())
}

pub fn target_version(svc: Service) -> &'static str {
    match svc {
        Service::Apache => manifest::APACHE_VERSION,
        Service::Nginx => manifest::NGINX_VERSION,
        Service::Mysql => mysql::build(&mysql::current()).map_or("", |b| b.version),
        Service::Redis => manifest::REDIS_VERSION,
        Service::Php => manifest::PHP_DEFAULT,
    }
}

fn install_php(build: bool) -> Result<()> {
    for b in manifest::PHP {
        let have = php::version(b.branch);
        // Never downgrade a newer source build.
        if have.as_deref().is_some_and(|h| !build && !newer(b.version, h)) {
            println!("  \x1b[32m✓\x1b[0m PHP {} is up to date", have.unwrap());
            continue;
        }
        php_branch(b.branch, build)?;
    }
    if php::current().is_none() {
        php::switch(manifest::PHP_DEFAULT)?;
    }
    Ok(())
}

pub fn php_branch(branch: &str, build: bool) -> Result<()> {
    let v = if build {
        php::install_from_source(branch)?
    } else {
        php::install_prebuilt(branch)?;
        php::version(branch).unwrap_or_default()
    };
    println!("  \x1b[32m✓\x1b[0m PHP {v}");
    Ok(())
}

pub fn build_php_now(branch: &str) -> Result<()> {
    refuse_root()?;
    paths::ensure_layout()?;
    ensure_deps(&[], true)?;
    php_branch(branch, true)
}

/// Install one MySQL version beside the others.
pub fn mysql_version(branch: &str) -> Result<()> {
    refuse_root()?;
    paths::ensure_layout()?;
    ensure_deps(&[Service::Mysql], false)?;
    mysql_branch(branch)
}

/// Is version a newer than b?
pub fn newer(a: &str, b: &str) -> bool {
    let n = |s: &str| -> Vec<u64> { s.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    n(a) > n(b)
}

pub fn install_service(svc: Service, build_php: bool) -> Result<()> {
    if svc == Service::Php {
        return install_php(build_php);
    }
    if svc == Service::Mysql {
        return install_mysql();
    }
    let want = target_version(svc);
    if svc.version().as_deref() == Some(want) {
        println!("  \x1b[32m✓\x1b[0m {} {want} is up to date", svc.name());
        return Ok(());
    }
    match svc {
        Service::Apache => apache()?,
        Service::Nginx => nginx()?,
        Service::Redis => redis()?,
        Service::Php | Service::Mysql => unreachable!(),
    }
    mark(svc, want)?;
    println!("  \x1b[32m✓\x1b[0m {} {want}", svc.name());
    Ok(())
}

fn refuse_root() -> Result<()> {
    if privilege::is_root() {
        bail!("run linugon as your normal user, not as root or with sudo");
    }
    Ok(())
}

/// Allow web servers to use port 80.
fn allow_low_ports() -> Result<()> {
    let low = Config::load()?.http_ports.iter().any(|p| *p < conf::unprivileged_from());
    let bins: Vec<String> = [(Service::Apache, "bin/apache/bin/httpd"), (Service::Nginx, "bin/nginx/sbin/nginx")]
        .into_iter()
        .filter(|(s, _)| low && s.installed() && !conf::has_port_cap(*s))
        .map(|(_, b)| paths::at(b).display().to_string())
        .collect();
    if bins.is_empty() {
        return Ok(());
    }
    let r = privilege::run(
        "let the web servers use port 80",
        r#"for f in "$@"; do setcap cap_net_bind_service=+ep "$f" || exit 1; done"#,
        &bins.iter().map(String::as_str).collect::<Vec<_>>(),
        &privilege::Auth::Terminal,
    );
    if let Err(e) = r {
        println!("  \x1b[33m!\x1b[0m {e:#}\n    Sites will use port 8080. Retry with: linugon install");
    }
    Ok(())
}

/// Install services, restarting those that ran.
pub fn apply(services: &[Service], build_php: bool) -> Result<()> {
    refuse_root()?;
    if manifest::ARCH != "x86_64" && manifest::ARCH != "aarch64" {
        bail!("linugon supports x86_64 and aarch64, not {}", manifest::ARCH);
    }
    paths::ensure_layout()?;
    let cfg = Config::load()?;
    cfg.save()?;
    heading("System requirements");
    ensure_deps(services, build_php)?;
    for s in services {
        heading(s.name());
        let running = s.pid().is_some();
        let before = s.version();
        if running && (*s == Service::Php || before.as_deref() != Some(target_version(*s))) {
            service::stop(*s)?;
        }
        install_service(*s, build_php)?;
        if s.is_web() {
            allow_low_ports()?;
        }
        if running && s.pid().is_none() {
            println!("  {}", service::start(*s)?);
        }
    }
    conf::write_all(&cfg)
}

/// Provide lg as a short name.
pub fn link_alias() -> Result<()> {
    paths::symlink("linugon", &paths::at("bin/lg"))
}

fn copy_self() -> Result<()> {
    let me = std::env::current_exe()?;
    let dest = paths::at("bin/linugon");
    if dest.exists() && me.canonicalize()? == dest.canonicalize()? {
        return Ok(());
    }
    let tmp = paths::at("bin/.linugon-new");
    std::fs::copy(&me, &tmp)?;
    std::fs::rename(&tmp, &dest)?;
    Ok(())
}

fn rc_files() -> Vec<PathBuf> {
    let h = paths::user_home();
    [".bashrc", ".zshrc"].iter().map(|f| h.join(f)).filter(|p| p.exists()).collect()
}

fn fish_file() -> PathBuf {
    paths::user_home().join(".config/fish/conf.d/linugon.fish")
}

fn rc_line() -> String {
    let f = paths::at("etc/env.sh");
    format!("[ -f \"{0}\" ] && . \"{0}\" {PATH_MARK}", f.display())
}

fn write_env() -> Result<()> {
    let root = paths::root().display();
    let text = format!(
        "export LINUGON_HOME=\"{root}\"\nexport PATH=\"{root}/bin:{root}/bin/php/current/bin:{root}/bin/node/current/bin:$PATH\"\n"
    );
    paths::write(&paths::at("etc/env.sh"), &text)
}

fn add_to_path() -> Result<()> {
    use std::io::Write;
    let line = rc_line();
    for rc in rc_files() {
        let text = std::fs::read_to_string(&rc)?;
        if !text.lines().any(|l| l == line) {
            let nl = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
            writeln!(std::fs::OpenOptions::new().append(true).open(&rc)?, "{nl}{line}")?;
            println!("  \x1b[32m✓\x1b[0m Added to {}", paths::pretty(&rc));
        }
    }
    let fish = fish_file();
    if fish.ancestors().nth(2).is_some_and(|d| d.is_dir()) {
        let root = paths::root().display();
        let text = format!("set -gx LINUGON_HOME \"{root}\"\nset -gx PATH \"{root}/bin\" \"{root}/bin/php/current/bin\" \"{root}/bin/node/current/bin\" $PATH\n");
        paths::write(&fish, &text)?;
        println!("  \x1b[32m✓\x1b[0m Added to {}", paths::pretty(&fish));
    }
    Ok(())
}

fn remove_from_path() -> Result<()> {
    let line = rc_line();
    for rc in rc_files() {
        let text = std::fs::read_to_string(&rc)?;
        if text.lines().any(|l| l == line) {
            let kept: String = text.split_inclusive('\n').filter(|l| l.trim_end_matches('\n') != line).collect();
            std::fs::write(&rc, kept)?;
        }
    }
    let _ = std::fs::remove_file(fish_file());
    Ok(())
}

pub struct Options {
    pub yes: bool,
    pub build_php: bool,
    pub no_path: bool,
    pub with: Vec<String>,
}

/// The full guided installation.
pub fn wizard(o: Options) -> Result<()> {
    refuse_root()?;
    println!("\n\x1b[1;36m  Linugon {}\x1b[0m  installs into {}", env!("CARGO_PKG_VERSION"), paths::pretty(paths::root()));
    let ask = !o.yes && picker::interactive();
    let with = |n: &str| o.with.iter().any(|w| w == n);
    let mut nginx = with("nginx") || Service::Nginx.installed();
    let mut redis = with("redis") || Service::Redis.installed();
    let mut node = true;
    let mut build_php = o.build_php;
    if ask {
        let item = |l: String, h: &str, checked, locked| Item { label: l, hint: h.into(), checked, locked };
        let core = |s: Service, h: &str| item(format!("{} {}", s.name(), target_version(s)), h, true, true);
        let picked = picker::pick(
            "Which services do you want?",
            vec![
                item(format!("Apache {}", manifest::APACHE_VERSION), "required · compiled here", true, true),
                item("PHP 8.2 – 8.5".into(), "required · 8.5 is the default", true, true),
                core(Service::Mysql, "required"),
                item(format!("Nginx {}", manifest::NGINX_VERSION), "alternative to Apache · compiled here", nginx, false),
                item(format!("Redis {}", manifest::REDIS_VERSION), "cache and queues · compiled here", redis, false),
                item("Node.js".into(), "current LTS and v20", node, false),
                item("Compile PHP".into(), "newest patches and pdo_sqlite · slower", build_php, false),
            ],
        )?;
        let Some(p) = picked else {
            println!("\n  Nothing was installed.");
            return Ok(());
        };
        (nginx, redis, node, build_php) = (p[3], p[4], p[5], p[6]);
    }
    let mut services = vec![Service::Apache, Service::Php, Service::Mysql];
    services.extend(nginx.then_some(Service::Nginx));
    services.extend(redis.then_some(Service::Redis));
    paths::ensure_layout()?;
    copy_self()?;
    link_alias()?;
    write_env()?;
    welcome_page()?;
    apply(&services, build_php)?;
    if node {
        heading("Node.js");
        for want in ["20", "lts"] {
            println!("  \x1b[32m✓\x1b[0m Node {}", node::install(want)?);
        }
        if node::current().is_none() {
            node::use_version(&node::install("lts")?)?;
        }
    }
    heading("Shell");
    if !o.no_path && (!ask || picker::confirm("Add linugon, php and node to your PATH?", true)?) {
        add_to_path()?;
    } else {
        println!("  To use it in a shell: . {}", paths::at("etc/env.sh").display());
    }
    println!("\n\x1b[1;32m  Linugon is ready.\x1b[0m Open a new terminal, then:\n");
    println!("    linugon start                              start everything");
    println!("    linugon add vhost ~/code/my-app my-app.test");
    println!("    linugon                                    open the dashboard\n");
    println!("  MySQL user: root, no password, this computer only.");
    Ok(())
}

fn welcome_page() -> Result<()> {
    let p = paths::at("www/index.php");
    if p.exists() {
        return Ok(());
    }
    paths::write(
        &p,
        "<?php\n$s = htmlspecialchars($_SERVER['SERVER_SOFTWARE'] ?? '');\necho \"<h1>Linugon is running</h1><p>PHP \" . PHP_VERSION . \" on $s</p>\";\n",
    )
}

pub fn uninstall(all: bool, purge: bool, yes: bool) -> Result<()> {
    refuse_root()?;
    if all {
        return uninstall_all(purge, yes);
    }
    if !picker::interactive() {
        bail!("this needs a terminal. To remove everything: linugon uninstall --all --yes");
    }
    let mut items = vec![];
    let mut what: Vec<Option<(Option<Service>, String)>> = vec![];
    for s in [Service::Apache, Service::Php, Service::Mysql, Service::Nginx, Service::Redis] {
        let Some(v) = s.version() else { continue };
        let hint = if s.core() { format!("{v} · default, locked") } else { v };
        items.push(Item { label: s.name().into(), hint, checked: false, locked: s.core() });
        what.push((!s.core()).then(|| (Some(s), String::new())));
    }
    let cur = node::current();
    for v in node::installed_names() {
        let hint = if cur.as_deref() == Some(&v) { "current" } else { "" };
        items.push(Item { label: format!("Node {v}"), hint: hint.into(), checked: false, locked: false });
        what.push(Some((None, v)));
    }
    if what.iter().all(Option::is_none) {
        println!("Only default services are installed, and those are locked.\nTo remove Linugon itself: linugon uninstall --all");
        return Ok(());
    }
    let picked = picker::pick("Select what to uninstall", items)?.unwrap_or_default();
    let chosen: Vec<_> = what.into_iter().zip(picked).filter(|(_, p)| *p).filter_map(|(w, _)| w).collect();
    if chosen.is_empty() {
        println!("\n  Nothing was removed.");
        return Ok(());
    }
    println!();
    for (svc, version) in chosen {
        match svc {
            Some(s) => {
                service::stop(s)?;
                std::fs::remove_dir_all(paths::at("bin").join(s.key()))?;
                let mut cfg = Config::load()?;
                if s == Service::Nginx && cfg.web == "nginx" {
                    cfg.web = "apache".into();
                    cfg.save()?;
                }
                println!("  \x1b[32m✓\x1b[0m Removed {}", s.name());
                if s == Service::Redis {
                    println!("    Its data stays in {}", paths::pretty(&paths::at("data/redis")));
                }
            }
            None => {
                std::fs::remove_dir_all(paths::at(format!("bin/node/node-{version}")))?;
                if node::current().as_deref() == Some(&version) {
                    let _ = std::fs::remove_file(paths::at("bin/node/current"));
                    if let Some(next) = node::installed_names().first() {
                        node::switch(next)?;
                    }
                }
                println!("  \x1b[32m✓\x1b[0m Removed Node {version}");
            }
        }
    }
    Ok(())
}

fn uninstall_all(purge: bool, yes: bool) -> Result<()> {
    let root = paths::root();
    if !crate::config::file().exists() {
        bail!("{} is not a Linugon installation", root.display());
    }
    println!("This removes Linugon and all its services from {}.", paths::pretty(root));
    if purge {
        println!("\x1b[1;31mAll databases, www/ and settings are deleted too.\x1b[0m");
    } else {
        println!("Kept: data/ (databases), www/ and etc/.");
    }
    if !yes && (!picker::interactive() || !picker::confirm("Continue?", false)?) {
        bail!("cancelled; nothing was removed");
    }
    for s in Service::ALL {
        service::stop(s)?;
    }
    let domains: Vec<String> = vhost::load()?.into_iter().map(|v| v.domain).collect();
    if let Err(e) = vhost::remove_from_hosts(&domains, &privilege::Auth::Terminal) {
        println!("\x1b[33m!\x1b[0m {e:#}");
    }
    remove_from_path()?;
    let mut dirs = vec!["bin", "run", "logs", "tmp", "cache"];
    if purge {
        dirs.extend(["etc", "data", "www"]);
    }
    for d in dirs {
        let p = paths::at(d);
        if p.exists() {
            std::fs::remove_dir_all(&p)?;
        }
    }
    // Succeeds only when nothing else remains.
    let _ = std::fs::remove_dir(root);
    println!("\x1b[32m✓\x1b[0m Linugon was removed");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_order() {
        assert!(super::newer("8.5.14", "8.5.8"));
        assert!(super::newer("v0.2.0", "0.1.9"));
        assert!(!super::newer("0.1.0", "0.1.0"));
    }
}
