//! Linugon command line.

mod addsite;
mod conf;
mod config;
mod fetch;
mod install;
mod manifest;
mod mysql;
mod node;
mod paths;
mod php;
mod picker;
mod privilege;
mod service;
mod tui;
mod update;
mod vhost;

use anyhow::{bail, Context, Result};
use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};
use config::Config;
use service::Service;
use std::os::unix::process::CommandExt;
use std::process::Command;

#[derive(Parser)]
#[command(
    name = "linugon",
    version,
    disable_version_flag = true,
    about = "Local PHP, Apache, Nginx, MySQL, Redis and Node stack",
    after_help = "Run linugon with no command to open the dashboard.\n\nExamples:\n  linugon start\n  linugon add vhost ~/code/my-app my-app.test\n  linugon php-version 8.4\n  linugon node-version 21.3\n  linugon mysql-version 9.7\n  linugon nginx start"
)]
struct Cli {
    /// Show the version
    #[arg(short = 'v', long = "version", visible_short_alias = 'V', action = ArgAction::Version)]
    version: Option<bool>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start all services
    Start,
    /// Stop all services
    Stop,
    /// Restart all services
    Restart,
    /// Show what is running
    Status,
    /// Control Apache
    Apache(Control),
    /// Control Nginx
    Nginx(Control),
    /// Control PHP-FPM
    Php(Control),
    /// Control MySQL, or open its client
    Mysql(MysqlControl),
    /// Control Redis
    Redis(Control),
    /// Switch PHP version, or list them
    PhpVersion {
        /// 8.2, 8.3, 8.4, 8.5 or ls
        version: Option<String>,
        /// Compile the newest release from php.net
        #[arg(long)]
        build: bool,
    },
    /// Switch Node version, installing it if needed
    NodeVersion {
        /// 20, 21.3, lts, latest, ls or ls-remote
        version: Option<String>,
    },
    /// Switch MySQL version, installing it if needed
    MysqlVersion {
        /// 8.4, 9.7 or ls
        version: Option<String>,
    },
    /// Add a site
    Add {
        #[command(subcommand)]
        what: Add,
    },
    /// Remove a site
    Remove {
        #[command(subcommand)]
        what: Remove,
    },
    /// List sites
    Vhosts,
    /// Print the log folder or entries
    Logs {
        service: Option<Service>,
        /// Keep following new entries
        #[arg(short, long, requires = "service")]
        follow: bool,
    },
    /// Install Linugon, or add services
    Install {
        /// Only these services; guided setup if omitted
        services: Vec<Service>,
        /// Do not ask questions
        #[arg(short, long, overrides_with = "yes")]
        yes: bool,
        /// Optional services for --yes: nginx,redis
        #[arg(long, value_delimiter = ',', value_parser = ["nginx", "redis"])]
        with: Vec<String>,
        /// Compile PHP from php.net sources
        #[arg(long)]
        build_php: bool,
        /// Leave shell startup files alone
        #[arg(long)]
        no_path: bool,
    },
    /// Uninstall optional services
    Uninstall {
        /// Remove Linugon completely, keeping your data
        #[arg(long)]
        all: bool,
        /// With --all, delete databases and settings too
        #[arg(long, requires = "all")]
        purge: bool,
        /// Do not ask for confirmation
        #[arg(short, long, requires = "all")]
        yes: bool,
    },
    /// Update linugon and its services
    Update {
        /// Skip updating linugon itself
        #[arg(long)]
        services: bool,
        /// Do not ask questions
        #[arg(short, long)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Action {
    Start,
    Stop,
    Restart,
    Status,
}

#[derive(Args)]
struct Control {
    action: Action,
}

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
struct MysqlControl {
    #[command(subcommand)]
    action: MysqlAction,
}

#[derive(Subcommand)]
enum MysqlAction {
    Start,
    Stop,
    Restart,
    Status,
    /// Open the MySQL client as root
    Shell {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Subcommand)]
enum Add {
    /// Serve a folder at a local domain
    Vhost {
        /// Project folder; public/ is detected
        path: String,
        /// For example my-app.test
        domain: String,
        /// Use this PHP version for the site
        #[arg(long)]
        php: Option<String>,
        /// Ask for the password in a window
        #[arg(long)]
        gui: bool,
    },
}

#[derive(Subcommand)]
enum Remove {
    /// Stop serving a local domain
    Vhost {
        domain: String,
        /// Ask for the password in a window
        #[arg(long)]
        gui: bool,
    },
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("\x1b[31m✗\x1b[0m {e:#}");
        std::process::exit(1);
    }
}

fn status() -> Result<()> {
    let cfg = Config::load()?;
    for s in Service::ALL {
        let st = s.status(&cfg);
        let (dot, state) = match (st.installed, st.pid) {
            (_, Some(p)) => ("\x1b[32m●\x1b[0m", format!("running  {:<9} {:<13} pid {p}", st.version, st.endpoint)),
            (true, None) => ("\x1b[31m○\x1b[0m", format!("stopped  {}", st.version)),
            _ => ("\x1b[2m·\x1b[0m", "not installed".into()),
        };
        println!("{dot} {:<8} {state}", s.name());
    }
    Ok(())
}

fn control(s: Service, a: Action) -> Result<()> {
    let msg = match a {
        Action::Start => service::start(s)?,
        Action::Stop => service::stop(s)?,
        Action::Restart => service::restart(s)?,
        Action::Status => match s.pid() {
            Some(p) => format!("{} is running (pid {p})", s.name()),
            None => format!("{} is not running", s.name()),
        },
    };
    println!("{msg}");
    Ok(())
}

/// Warn when another install wins on PATH.
fn warn_shadowed(cmd: &str) {
    let ours = paths::at(format!("bin/{cmd}/current/bin/{cmd}"));
    let path = std::env::var("PATH").unwrap_or_default();
    let first = path.split(':').map(|d| std::path::Path::new(d).join(cmd)).find(|p| p.is_file());
    if let Some(p) = first.filter(|p| *p != ours) {
        println!("\x1b[33m!\x1b[0m Your shell still finds {} first. Run: . {}", p.display(), paths::at("etc/env.sh").display());
    }
}

fn auth(gui: bool) -> privilege::Auth {
    if gui { privilege::Auth::Window } else { privilege::Auth::Terminal }
}

fn php_version(version: Option<String>, build: bool) -> Result<()> {
    let version = version.filter(|v| v != "ls");
    let Some(v) = version else {
        if build {
            bail!("say which version to build, for example: linugon php-version 8.4 --build");
        }
        println!("{}", php::list());
        return Ok(());
    };
    let b = php::parse_branch(&v)?;
    if build {
        let was = service::php_pidfile(b).exists() && Service::Php.pid().is_some();
        if was {
            service::stop(Service::Php)?;
        }
        install::build_php_now(b)?;
        if was {
            service::start(Service::Php)?;
        }
    } else if php::version(b).is_none() {
        paths::ensure_layout()?;
        install::php_branch(b, false)?;
    }
    println!("{}", php::switch(b)?);
    warn_shadowed("php");
    Ok(())
}

fn mysql_version(version: Option<String>) -> Result<()> {
    let Some(v) = version.filter(|v| v != "ls") else {
        println!("{}", mysql::list());
        return Ok(());
    };
    let b = mysql::parse_branch(&v)?;
    if mysql::version(b).is_none() {
        install::mysql_version(b)?;
    }
    println!("{}", mysql::switch(b)?);
    Ok(())
}

fn logs(service: Option<Service>, follow: bool) -> Result<()> {
    let Some(s) = service else {
        println!("{}", paths::logs().display());
        return Ok(());
    };
    let log = s.main_log();
    if !log.exists() {
        bail!("no log yet at {}", log.display());
    }
    let mut c = Command::new("tail");
    c.args(["-n", "50"]);
    if follow {
        c.arg("-F");
    }
    Err(c.arg(log).exec()).context("cannot run tail")
}

fn run(cli: Cli) -> Result<()> {
    let Some(cmd) = cli.command else {
        if !config::file().exists() {
            bail!("Linugon is not set up yet. Run: linugon install");
        }
        return if picker::interactive() { tui::run() } else { status() };
    };
    match cmd {
        Cmd::Start => println!("{}", tui::start_all()?),
        Cmd::Stop => println!("{}", tui::stop_all()?),
        Cmd::Restart => {
            tui::stop_all()?;
            println!("{}", tui::start_all()?);
        }
        Cmd::Status => status()?,
        Cmd::Apache(c) => control(Service::Apache, c.action)?,
        Cmd::Nginx(c) => control(Service::Nginx, c.action)?,
        Cmd::Php(c) => control(Service::Php, c.action)?,
        Cmd::Redis(c) => control(Service::Redis, c.action)?,
        Cmd::Mysql(c) => match c.action {
            MysqlAction::Start => control(Service::Mysql, Action::Start)?,
            MysqlAction::Stop => control(Service::Mysql, Action::Stop)?,
            MysqlAction::Restart => control(Service::Mysql, Action::Restart)?,
            MysqlAction::Status => control(Service::Mysql, Action::Status)?,
            MysqlAction::Shell { args } => {
                let conf = format!("--defaults-file={}", paths::at("etc/mysql/my.cnf").display());
                let e = Command::new(Service::Mysql.dir().join("bin/mysql")).args([&conf, "-uroot"]).args(args).exec();
                return Err(e).context("cannot open the MySQL client");
            }
        },
        Cmd::PhpVersion { version, build } => php_version(version, build)?,
        Cmd::NodeVersion { version } => match version.as_deref() {
            None | Some("ls") => println!("{}", node::list()),
            Some("ls-remote") => println!("{}", node::list_remote()?),
            Some(v) => {
                println!("{}", node::use_version(v)?);
                warn_shadowed("node");
            }
        },
        Cmd::MysqlVersion { version } => mysql_version(version)?,
        Cmd::Add { what: Add::Vhost { path, domain, php, gui } } => {
            let php = php.map(|p| php::parse_branch(&p).map(String::from)).transpose()?;
            println!("\x1b[32m✓\x1b[0m {}", vhost::add(&path, &domain, php, &auth(gui))?);
        }
        Cmd::Remove { what: Remove::Vhost { domain, gui } } => vhost::remove(&domain, &auth(gui))?,
        Cmd::Vhosts => {
            let cfg = Config::load()?;
            let list = vhost::load()?;
            if list.is_empty() {
                println!("No sites yet. Add one with: linugon add vhost <folder> <domain>");
            }
            for v in list {
                let php = v.php.map(|p| format!("  PHP {p}")).unwrap_or_default();
                println!("{}  →  {}{php}", service::site_url(&cfg, &v.domain), paths::pretty(v.root.as_ref()));
            }
        }
        Cmd::Logs { service, follow } => logs(service, follow)?,
        Cmd::Install { services, yes, with, build_php, no_path } => {
            if services.is_empty() {
                install::wizard(install::Options { yes, build_php, no_path, with })?
            } else {
                install::apply(&services, build_php)?
            }
        }
        Cmd::Uninstall { all, purge, yes } => install::uninstall(all, purge, yes)?,
        Cmd::Update { services, yes } => update::run(services, yes)?,
    }
    Ok(())
}
