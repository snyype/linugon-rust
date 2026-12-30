//! Generated service configuration.

use crate::{config::Config, mysql, paths, service::Service, vhost::{self, Vhost}};
use anyhow::Result;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

const HEADER: &str = "# Generated; edit files in custom/ instead.\n";

fn binary(svc: Service) -> PathBuf {
    match svc {
        Service::Nginx => paths::at("bin/nginx/sbin/nginx"),
        _ => paths::at("bin/apache/bin/httpd"),
    }
}

/// Did setcap allow low ports?
pub fn has_port_cap(svc: Service) -> bool {
    let Ok(path) = CString::new(binary(svc).as_os_str().as_bytes()) else { return false };
    let n = unsafe {
        libc::getxattr(path.as_ptr(), c"security.capability".as_ptr(), std::ptr::null_mut(), 0)
    };
    n > 0
}

pub fn unprivileged_from() -> u16 {
    std::fs::read_to_string("/proc/sys/net/ipv4/ip_unprivileged_port_start")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(1024)
}

/// Configured ports the server may bind.
pub fn usable_ports(svc: Service, cfg: &Config) -> Vec<u16> {
    let (cap, from) = (has_port_cap(svc), unprivileged_from());
    cfg.http_ports.iter().copied().filter(|p| cap || *p >= from).collect()
}

pub fn write_all(cfg: &Config) -> Result<()> {
    paths::ensure_layout()?;
    let vhosts = vhost::load()?;
    apache(cfg, &vhosts)?;
    nginx(cfg, &vhosts)?;
    mysql(cfg)?;
    redis(cfg)
}

/// Remove configs of deleted sites.
fn prune(dir: &str, vhosts: &[Vhost]) -> Result<()> {
    for e in std::fs::read_dir(paths::at(dir))?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !vhosts.iter().any(|v| format!("{}.conf", v.domain) == name) {
            std::fs::remove_file(e.path())?;
        }
    }
    Ok(())
}

fn sock(v: Option<&str>) -> String {
    let name = v.map(|b| format!("php-{b}.sock")).unwrap_or_else(|| "php.sock".into());
    paths::at("run").join(name).display().to_string()
}

fn apache(cfg: &Config, vhosts: &[Vhost]) -> Result<()> {
    let root = paths::root().display();
    let ports = usable_ports(Service::Apache, cfg);
    let mut c = format!("{HEADER}\nServerRoot \"{root}/bin/apache\"\n");
    // Some modules may be compiled in.
    for (name, file) in [
        ("mpm_event", "mpm_event"), ("unixd", "unixd"), ("authn_core", "authn_core"),
        ("authn_file", "authn_file"), ("authz_core", "authz_core"), ("authz_host", "authz_host"),
        ("authz_user", "authz_user"), ("auth_basic", "auth_basic"), ("access_compat", "access_compat"),
        ("reqtimeout", "reqtimeout"), ("filter", "filter"), ("deflate", "deflate"), ("mime", "mime"),
        ("log_config", "log_config"), ("env", "env"), ("expires", "expires"), ("headers", "headers"),
        ("setenvif", "setenvif"), ("proxy", "proxy"), ("proxy_fcgi", "proxy_fcgi"),
        ("proxy_http", "proxy_http"), ("proxy_wstunnel", "proxy_wstunnel"),
        ("autoindex", "autoindex"), ("dir", "dir"), ("negotiation", "negotiation"),
        ("alias", "alias"), ("rewrite", "rewrite"),
    ] {
        if paths::at(format!("bin/apache/modules/mod_{file}.so")).exists() {
            c += &format!("LoadModule {name}_module modules/mod_{file}.so\n");
        }
    }
    for p in &ports {
        c += &format!("Listen {}:{p}\n", cfg.listen);
    }
    c += &format!(
        r#"
ServerName localhost
PidFile "{root}/run/apache.pid"
DefaultRuntimeDir "{root}/run"
TypesConfig conf/mime.types
DirectoryIndex index.php index.html
ErrorLog "{root}/logs/apache/error.log"
LogLevel warn
LogFormat "%h %l %u %t \"%r\" %>s %b \"%{{Referer}}i\" \"%{{User-agent}}i\"" combined
CustomLog "{root}/logs/apache/access.log" combined
ServerTokens Prod
EnableSendfile off

<Directory />
    AllowOverride None
    Require all denied
</Directory>
<FilesMatch "^\.ht">
    Require all denied
</FilesMatch>

<FilesMatch "\.php$">
    <If "-f %{{REQUEST_FILENAME}}">
        SetHandler "proxy:unix:{sock}|fcgi://localhost"
    </If>
</FilesMatch>

IncludeOptional "{root}/etc/apache/custom/*.conf"
"#,
        sock = sock(None)
    );
    let on = ports.iter().map(|p| format!("*:{p}")).collect::<Vec<_>>().join(" ");
    c += &format!(
        r#"
<VirtualHost {on}>
    ServerName localhost
    DocumentRoot "{root}/www"
    <Directory "{root}/www">
        Options Indexes FollowSymLinks
        AllowOverride All
        CGIPassAuth On
        Require all granted
    </Directory>
</VirtualHost>

IncludeOptional "{root}/etc/apache/vhosts/*.conf"
"#
    );
    paths::write(&paths::at("etc/apache/httpd.conf"), &c)?;

    prune("etc/apache/vhosts", vhosts)?;
    for v in vhosts {
        let (domain, dir) = (&v.domain, &v.root);
        let php = v.php.as_deref().map(|b| format!(
            "    <FilesMatch \"\\.php$\">\n        <If \"-f %{{REQUEST_FILENAME}}\">\n            SetHandler \"proxy:unix:{}|fcgi://localhost\"\n        </If>\n    </FilesMatch>\n",
            sock(Some(b))
        )).unwrap_or_default();
        let text = format!(
            r#"{HEADER}
<VirtualHost {on}>
    ServerName {domain}
    DocumentRoot "{dir}"
    <Directory "{dir}">
        Options FollowSymLinks
        AllowOverride All
        CGIPassAuth On
        Require all granted
    </Directory>
{php}    ErrorLog "{root}/logs/apache/{domain}-error.log"
    CustomLog "{root}/logs/apache/{domain}-access.log" combined
    IncludeOptional "{root}/etc/apache/custom/{domain}.inc"
</VirtualHost>
"#
        );
        paths::write(&paths::at(format!("etc/apache/vhosts/{domain}.conf")), &text)?;
    }
    Ok(())
}

fn nginx(cfg: &Config, vhosts: &[Vhost]) -> Result<()> {
    let root = paths::root().display();
    let ports = usable_ports(Service::Nginx, cfg);
    let listen = |default: bool| {
        ports
            .iter()
            .map(|p| format!("    listen {}:{p}{};\n", cfg.listen, if default { " default_server" } else { "" }))
            .collect::<String>()
    };
    let body = |sock: String| {
        format!(
            r#"    index index.php index.html;
    location / {{
        try_files $uri $uri/ /index.php?$query_string;
    }}
    location ~ \.php$ {{
        try_files $uri =404;
        include "{root}/bin/nginx/conf/fastcgi.conf";
        fastcgi_pass "unix:{sock}";
        fastcgi_read_timeout 300;
    }}
    location ~ /\.(?!well-known) {{
        deny all;
    }}
"#
        )
    };
    let c = format!(
        r#"{HEADER}
worker_processes auto;
pid "{root}/run/nginx.pid";
error_log "{root}/logs/nginx/error.log" warn;
events {{
    worker_connections 1024;
}}
http {{
    include "{root}/bin/nginx/conf/mime.types";
    default_type application/octet-stream;
    access_log "{root}/logs/nginx/access.log";
    client_body_temp_path "{root}/tmp/nginx/body";
    proxy_temp_path "{root}/tmp/nginx/proxy";
    fastcgi_temp_path "{root}/tmp/nginx/fastcgi";
    uwsgi_temp_path "{root}/tmp/nginx/uwsgi";
    scgi_temp_path "{root}/tmp/nginx/scgi";
    client_max_body_size 64m;
    server_names_hash_bucket_size 128;
    keepalive_timeout 65;
    include "{root}/etc/nginx/custom/*.conf";
    server {{
{listen}    server_name localhost;
    root "{root}/www";
    autoindex on;
{body}    }}
    include "{root}/etc/nginx/vhosts/*.conf";
}}
"#,
        listen = listen(true),
        body = body(sock(None))
    );
    paths::write(&paths::at("etc/nginx/nginx.conf"), &c)?;

    prune("etc/nginx/vhosts", vhosts)?;
    for v in vhosts {
        let (domain, dir) = (&v.domain, &v.root);
        // A glob tolerates a missing file.
        let text = format!(
            r#"{HEADER}
server {{
{listen}    server_name {domain};
    root "{dir}";
    access_log "{root}/logs/nginx/{domain}-access.log";
    error_log "{root}/logs/nginx/{domain}-error.log";
    include "{root}/etc/nginx/custom/{domain}.in[c]";
{body}}}
"#,
            listen = listen(false),
            body = body(sock(v.php.as_deref()))
        );
        paths::write(&paths::at(format!("etc/nginx/vhosts/{domain}.conf")), &text)?;
    }
    Ok(())
}

fn mysql(cfg: &Config) -> Result<()> {
    let root = paths::root().display();
    let text = format!(
        r#"{HEADER}
[mysqld]
basedir={base}
datadir={data}
tmpdir={root}/tmp
socket={root}/run/mysql.sock
pid-file={root}/run/mysql.pid
log-error={root}/logs/mysql/mysqld.log
bind-address={listen}
port={port}
mysqlx=OFF

[client]
socket={root}/run/mysql.sock

!includedir {root}/etc/mysql/custom
"#,
        base = mysql::dir(&cfg.mysql_version).display(),
        data = mysql::data(&cfg.mysql_version).display(),
        listen = cfg.listen,
        port = cfg.mysql_port
    );
    paths::write(&paths::at("etc/mysql/my.cnf"), &text)
}

fn redis(cfg: &Config) -> Result<()> {
    let root = paths::root().display();
    let text = format!(
        r#"{HEADER}
bind {listen}
port {port}
unixsocket "{root}/run/redis.sock"
unixsocketperm 700
daemonize yes
pidfile "{root}/run/redis.pid"
logfile "{root}/logs/redis/redis.log"
dir "{root}/data/redis"
include "{root}/etc/redis/custom/*.conf"
"#,
        listen = cfg.listen,
        port = cfg.redis_port
    );
    paths::write(&paths::at("etc/redis/redis.conf"), &text)
}
