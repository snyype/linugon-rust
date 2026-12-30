//! User settings in etc/linugon.toml.

use crate::{manifest, mysql, paths, service::Service};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Either "apache" or "nginx".
    pub web: String,
    /// Use "0.0.0.0" for network access.
    pub listen: String,
    pub http_ports: Vec<u16>,
    pub mysql_port: u16,
    pub mysql_version: String,
    pub redis_port: u16,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            web: "apache".into(),
            listen: "127.0.0.1".into(),
            http_ports: vec![80, 8080],
            mysql_port: 3306,
            mysql_version: manifest::MYSQL_DEFAULT.into(),
            redis_port: 6379,
        }
    }
}

pub fn file() -> std::path::PathBuf {
    paths::at("etc/linugon.toml")
}

impl Config {
    pub fn load() -> Result<Config> {
        match std::fs::read_to_string(file()) {
            Ok(s) => toml::from_str::<Config>(&s)
                .map_err(Into::into)
                .and_then(|c| mysql::build(&c.mysql_version).map(|_| c))
                .with_context(|| format!("invalid {}", file().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", file().display())),
        }
    }
    pub fn save(&self) -> Result<()> {
        paths::write(&file(), &toml::to_string(self)?)
    }
    pub fn web(&self) -> Service {
        if self.web == "nginx" { Service::Nginx } else { Service::Apache }
    }
}
