//! Service control; returns messages, never prints.

use crate::{conf, config::Config, fetch, mysql, paths, php, vhost};
use anyhow::{bail, Result};
use std::fs::{self, File};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum Service {
    Apache,
    Nginx,
    Php,
    Mysql,
    Redis,
}

#[derive(Clone)]
pub struct Status {
    pub installed: bool,
    pub pid: Option<i32>,
    pub version: String,
    pub endpoint: String,
    pub uptime: Option<Duration>,
    pub rss_mb: u64,
}

impl Service {
    pub const ALL: [Service; 5] =
        [Service::Apache, Service::Nginx, Service::Php, Service::Mysql, Service::Redis];

    pub fn name(self) -> &'static str {
        match self {
            Service::Apache => "Apache",
            Service::Nginx => "Nginx",
            Service::Php => "PHP-FPM",
            Service::Mysql => "MySQL",
            Service::Redis => "Redis",
        }
    }
    /// Directory name under bin/, etc/ and logs/.
    pub fn key(self) -> &'static str {
        match self {
            Service::Apache => "apache",
            Service::Nginx => "nginx",
            Service::Php => "php",
            Service::Mysql => "mysql",
            Service::Redis => "redis",
        }
    }
    /// Core services cannot be uninstalled individually.
    pub fn core(self) -> bool {
        matches!(self, Service::Apache | Service::Php | Service::Mysql)
    }
    pub fn is_web(self) -> bool {
        matches!(self, Service::Apache | Service::Nginx)
    }
    pub fn version(self) -> Option<String> {
        if self == Service::Php {
            return php::current().and_then(|b| php::version(&b));
        }
        marker(&self.dir())
    }
    /// Where the selected version is installed.
    pub fn dir(self) -> PathBuf {
        match self {
            Service::Mysql => mysql::dir(&mysql::current()),
            _ => paths::at("bin").join(self.key()),
        }
    }
    pub fn installed(self) -> bool {
        self.version().is_some()
    }
    pub fn log_dir(self) -> PathBuf {
        paths::logs().join(self.key())
    }
    fn pidfile(self) -> PathBuf {
        match self {
            Service::Php => php_pidfile(&php::current().unwrap_or_default()),
            _ => paths::at("run").join(format!("{}.pid", self.key())),
        }
    }
    pub fn pid(self) -> Option<i32> {
        live_pid(&self.pidfile(), self.comm())
    }
    fn comm(self) -> &'static str {
        match self {
            Service::Apache => "httpd",
            Service::Nginx => "nginx",
            Service::Php => "php-fpm",
            Service::Mysql => "mysqld",
            Service::Redis => "redis-server",
        }
    }
    /// The log most useful for troubleshooting.
    pub fn main_log(self) -> PathBuf {
        let f = match self {
            Service::Apache | Service::Nginx => "error.log".to_string(),
            Service::Php => format!("php-{}.log", php::current().unwrap_or_default()),
            Service::Mysql => "mysqld.log".into(),
            Service::Redis => "redis.log".into(),
        };
        self.log_dir().join(f)
    }

    fn ports(self, cfg: &Config) -> Vec<u16> {
        match self {
            Service::Apache | Service::Nginx => conf::usable_ports(self, cfg),
            Service::Mysql => vec![cfg.mysql_port],
            Service::Redis => vec![cfg.redis_port],
            Service::Php => vec![],
        }
    }

    pub fn status(self, cfg: &Config) -> Status {
        let version = self.version();
        let pid = self.pid();
        let (uptime, rss_mb) = pid.map(proc_info).unwrap_or((None, 0));
        let endpoint = match self {
            Service::Php => "run/php.sock".to_string(),
            _ => self.ports(cfg).iter().map(|p| format!(":{p}")).collect::<Vec<_>>().join(" "),
        };
        Status {
            installed: version.is_some(),
            version: version.unwrap_or_default(),
            pid,
            endpoint,
            uptime,
            rss_mb,
        }
    }
}

/// Version recorded by a finished install.
pub fn marker(dir: &std::path::Path) -> Option<String> {
    fs::read_to_string(dir.join(".linugon-version")).ok().map(|s| s.trim().to_string())
}

pub fn php_pidfile(branch: &str) -> PathBuf {
    paths::at(format!("run/php-{branch}.pid"))
}

/// Live PID, checked by process name.
fn live_pid(file: &std::path::Path, comm: &str) -> Option<i32> {
    let pid: i32 = fs::read_to_string(file).ok()?.trim().parse().ok()?;
    let name = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    (pid > 1 && name.starts_with(comm)).then_some(pid)
}

/// Uptime and memory, including direct children.
fn proc_info(pid: i32) -> (Option<Duration>, u64) {
    // Index 0 is field 3 of proc(5).
    let stat = |p: i32| -> Option<Vec<String>> {
        let s = fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
        Some(s.rsplit_once(')')?.1.split_whitespace().map(String::from).collect())
    };
    let (tick, page) = unsafe {
        (libc::sysconf(libc::_SC_CLK_TCK) as f64, libc::sysconf(libc::_SC_PAGESIZE) as u64)
    };
    let uptime = (|| {
        let up: f64 = fs::read_to_string("/proc/uptime").ok()?.split(' ').next()?.parse().ok()?;
        let start: f64 = stat(pid)?.get(19)?.parse().ok()?;
        Some(Duration::from_secs_f64((up - start / tick).max(0.0)))
    })();
    let mut pages = 0;
    for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(p) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let Some(s) = stat(p) else { continue };
        if p == pid || s.get(1).is_some_and(|pp| *pp == pid.to_string()) {
            pages += s.get(21).and_then(|r| r.parse::<u64>().ok()).unwrap_or(0);
        }
    }
    (uptime, pages * page / 1_000_000)
}

fn port_busy(port: u16) -> bool {
    let a = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok()
}

/// Wait until a dying process releases ports.
pub fn wait_ports_free(svc: Service, cfg: &Config) {
    let ports = svc.ports(cfg);
    wait(20, || !ports.iter().any(|p| port_busy(*p)));
}

fn wait(limit: u64, mut ok: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(limit) {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    ok()
}

/// Launch a daemon and wait for it.
fn launch(
    svc: Service,
    program: PathBuf,
    args: &[String],
    env: &[(&str, String)],
    log: PathBuf,
    mut up: impl FnMut() -> bool,
) -> Result<()> {
    let startup = svc.log_dir().join("startup.log");
    let out = File::create(&startup)?;
    let status = Command::new(&program)
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(paths::root())
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .status()?;
    if status.success() && wait(20, &mut up) {
        return Ok(());
    }
    let mut why = fetch::tail(&startup, 8);
    if why.trim().is_empty() {
        why = fetch::tail(&log, 8);
    }
    bail!("{} did not start.\n{why}\nLogs: {}", svc.name(), svc.log_dir().display())
}

fn stop_pid(svc: Service, pidfile: &std::path::Path) -> Result<bool> {
    let Some(pid) = live_pid(pidfile, svc.comm()) else { return Ok(false) };
    unsafe { libc::kill(pid, libc::SIGTERM) };
    // Never SIGKILL: MySQL could lose data.
    if !wait(60, || live_pid(pidfile, svc.comm()).is_none()) {
        bail!("{} (pid {pid}) is still shutting down after 60 seconds", svc.name());
    }
    let _ = fs::remove_file(pidfile);
    Ok(true)
}

pub fn start_fpm(branch: &str) -> Result<bool> {
    let pidfile = php_pidfile(branch);
    if live_pid(&pidfile, "php-fpm").is_some() {
        return Ok(false);
    }
    php::write_config(branch)?;
    let sock = paths::at(format!("run/php-{branch}.sock"));
    let etc = paths::at(format!("etc/php/php-{branch}"));
    let args = [
        "-y".into(),
        etc.join("php-fpm.conf").display().to_string(),
        "-c".into(),
        etc.join("php.ini").display().to_string(),
    ];
    launch(
        Service::Php,
        paths::at(format!("bin/php/php-{branch}/sbin/php-fpm")),
        &args,
        &[("PHP_INI_SCAN_DIR", etc.join("conf.d").display().to_string())],
        paths::logs().join(format!("php/php-{branch}.log")),
        || live_pid(&pidfile, "php-fpm").is_some() && sock.exists(),
    )?;
    Ok(true)
}

/// Stop PHP versions no site uses.
pub fn stop_unused_fpm() -> Result<()> {
    let needed = php::needed()?;
    for b in php::installed() {
        if !needed.contains(&b) {
            stop_pid(Service::Php, &php_pidfile(&b))?;
        }
    }
    Ok(())
}

pub fn start(svc: Service) -> Result<String> {
    let mut cfg = Config::load()?;
    let Some(version) = svc.version() else {
        bail!("{} is not installed. Run: linugon install {}", svc.name(), svc.key());
    };
    paths::ensure_layout()?;
    let name = svc.name();

    if svc == Service::Php {
        let mut started = vec![];
        for b in php::needed()? {
            if start_fpm(&b)? {
                started.push(b);
            }
        }
        return Ok(if started.is_empty() {
            format!("{name} is already running")
        } else {
            format!("{name} started ({})", started.join(", "))
        });
    }
    if svc.pid().is_some() {
        return Ok(format!("{name} is already running"));
    }

    // Apache and Nginx share ports.
    let mut note = String::new();
    if svc.is_web() {
        let other = if svc == Service::Apache { Service::Nginx } else { Service::Apache };
        if stop_pid(other, &other.pidfile())? {
            note = format!(" (stopped {}, which uses the same ports)", other.name());
        }
        if cfg.web != svc.key() {
            cfg.web = svc.key().into();
            cfg.save()?;
        }
    }

    let ports = svc.ports(&cfg);
    if let Some(p) = ports.iter().find(|p| port_busy(**p)) {
        bail!(
            "{name} cannot start: port {p} is used by another program.\n\
             See which one with: ss -ltnp 'sport = :{p}'\n\
             Or change the port in {}",
            crate::config::file().display()
        );
    }

    conf::write_all(&cfg)?;
    let bin = svc.dir();
    let etc = paths::at("etc").join(svc.key());
    let s = |p: PathBuf| p.display().to_string();
    let (program, args) = match svc {
        Service::Apache => {
            (bin.join("bin/httpd"), vec!["-f".into(), s(etc.join("httpd.conf")), "-k".into(), "start".into()])
        }
        Service::Nginx => (bin.join("sbin/nginx"), nginx_args()),
        Service::Mysql => (
            bin.join("bin/mysqld"),
            vec![format!("--defaults-file={}", s(etc.join("my.cnf"))), "--daemonize".into()],
        ),
        Service::Redis => (bin.join("bin/redis-server"), vec![s(etc.join("redis.conf"))]),
        Service::Php => unreachable!(),
    };
    launch(svc, program, &args, &[], svc.main_log(), || {
        svc.pid().is_some() && ports.iter().all(|p| port_busy(*p))
    })?;
    Ok(format!("{name} {version} started{note}"))
}

fn nginx_args() -> Vec<String> {
    vec![
        "-e".into(),
        paths::logs().join("nginx/error.log").display().to_string(),
        "-p".into(),
        paths::root().display().to_string(),
        "-c".into(),
        paths::at("etc/nginx/nginx.conf").display().to_string(),
    ]
}

pub fn stop(svc: Service) -> Result<String> {
    let mut stopped = false;
    if svc == Service::Php {
        for b in php::installed() {
            stopped |= stop_pid(svc, &php_pidfile(&b))?;
        }
    } else {
        stopped = stop_pid(svc, &svc.pidfile())?;
    }
    Ok(format!("{} {}", svc.name(), if stopped { "stopped" } else { "is not running" }))
}

pub fn restart(svc: Service) -> Result<String> {
    stop(svc)?;
    start(svc)
}

/// Services covered by "start everything".
pub fn default_set() -> Result<Vec<Service>> {
    let web = Config::load()?.web();
    Ok([Service::Mysql, Service::Redis, Service::Php, web]
        .into_iter()
        .filter(|s| s.installed() || s.core())
        .collect())
}

/// Test the generated web server config.
fn check_web(svc: Service) -> Result<()> {
    let (bin, mut args) = match svc {
        Service::Nginx => (paths::at("bin/nginx/sbin/nginx"), nginx_args()),
        _ => (
            paths::at("bin/apache/bin/httpd"),
            vec!["-f".into(), paths::at("etc/apache/httpd.conf").display().to_string()],
        ),
    };
    args.push("-t".into());
    let out = Command::new(bin).args(args).output()?;
    if !out.status.success() {
        bail!("{} rejected its configuration:\n{}", svc.name(), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Regenerate configs and reload without downtime.
pub fn reload_web() -> Result<()> {
    conf::write_all(&Config::load()?)?;
    for svc in [Service::Apache, Service::Nginx] {
        if svc.installed() {
            check_web(svc)?;
        }
        if let Some(pid) = svc.pid() {
            // Each server has its reload signal.
            let sig = if svc == Service::Apache { libc::SIGUSR1 } else { libc::SIGHUP };
            unsafe { libc::kill(pid, sig) };
        }
    }
    // Sites may need other PHP versions.
    if Service::Php.pid().is_some() {
        start(Service::Php)?;
        stop_unused_fpm()?;
    }
    Ok(())
}

/// Browser address of a site.
pub fn site_url(cfg: &Config, domain: &str) -> String {
    match conf::usable_ports(cfg.web(), cfg).first() {
        Some(80) | None => format!("http://{domain}"),
        Some(p) => format!("http://{domain}:{p}"),
    }
}

pub fn sites() -> Vec<vhost::Vhost> {
    vhost::load().unwrap_or_default()
}
