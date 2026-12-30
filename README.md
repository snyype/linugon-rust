# Linugon

A local web development stack for Linux, in one folder and one command.
PHP 8.2 to 8.5, Apache, Nginx, MySQL, Redis and Node.js, with a terminal dashboard.
No containers. Services run as your own user.

Website: <https://snyype.github.io/linugon-rust/>
and [changelog](https://snyype.github.io/linugon-rust/changelog.html)

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/snyype/linugon-rust/main/install.sh | sh
```

The installer asks which services you want:

| Service | | Where it comes from |
|---|---|---|
| Apache 2.4 | required | compiled on your machine |
| PHP 8.2, 8.3, 8.4, 8.5 | required | prebuilt, or compiled from php.net |
| MySQL 8.4 | required | official build; 9.7 with `linugon mysql-version 9.7` |
| Nginx | optional | compiled on your machine |
| Redis | optional | compiled on your machine |
| Node.js (current LTS and v20) | optional | official build |

It works on x86_64 and ARM64 with pacman, apt, dnf or zypper. Your password is needed
only to install missing system packages, to let the web server use port 80, and to edit
`/etc/hosts`. Every download is checked against a SHA-256 checksum.

Pass options after `-s --`, for example without questions and with extras:

```sh
curl -fsSL https://raw.githubusercontent.com/snyype/linugon-rust/main/install.sh | sh -s -- --yes --with nginx,redis
```

`--build-php` compiles PHP, `--no-path` leaves your shell files alone, and setting
`LINUGON_HOME` or `LINUGON_VERSION` picks another folder or release.

## Use

```sh
linugon                      # dashboard
linugon start                # start everything
linugon stop
linugon status

linugon apache start         # also stop, restart, status
linugon nginx start          # replaces Apache, same ports
linugon mysql stop
linugon mysql shell          # MySQL client as root

linugon add vhost ~/code/my-app my-app.test
linugon add vhost ~/code/old-app old-app.test --php 8.2
linugon remove vhost my-app.test
linugon vhosts

linugon php-version 8.4      # switch
linugon php-version ls
linugon php-version 8.4 --build
linugon node-version 21.3    # switch, installing if needed
linugon node-version ls      # or ls-remote
linugon mysql-version 9.7    # switch, installing if needed
linugon mysql-version ls

linugon logs                 # log folder
linugon logs mysql -f        # follow one log

linugon install redis        # add a service later
linugon uninstall            # remove optional services
linugon update               # update linugon and services
linugon help
linugon --version            # or -v
```

**Sites.** `add vhost` detects a `public/` folder (Laravel, Symfony), configures both
Apache and Nginx, and adds the domain to `/etc/hosts`. It asks for your password in the
terminal; add `--gui` for a desktop dialog. In the dashboard, press `tab` to pick a
folder and an address instead.

Good endings are `.test`, `.localhost` (needs no password), `.internal` and `.example`.
`.local` is refused because network discovery uses it.

**Web servers.** Apache and Nginx share ports 80 and 8080, so only one runs at a time.
`linugon start` starts the one you used last. If port 80 was not allowed, sites use 8080.

**MySQL.** User `root` with no password, reachable only from this computer.
One version runs at a time, on the same port and socket. Each version has its own
databases, because MySQL cannot open data again in an older version once a newer one has
upgraded it. A new version starts empty; to copy a database into it:

```sh
linugon mysql-version 8.4 && linugon mysql start
~/linugon/bin/mysql/bin/mysqldump --defaults-file=$HOME/linugon/etc/mysql/my.cnf -uroot \
  --routines --triggers --events --databases my_app > my_app.sql
linugon mysql-version 9.7
linugon mysql shell < my_app.sql
```

Settings in `etc/mysql/custom/` apply to every version. Put them under `[mysqld-8.4]` or
`[mysqld-9.7]` instead of `[mysqld]` for one version only.

## Folders

```
~/linugon/
  bin/      linugon, apache, nginx, mysql (8.4), mysql-9.7, redis, php/php-8.x, node/node-x.y.z
  etc/      settings
  data/     mysql (8.4), mysql-9.7, redis
  logs/     one folder per service
  run/      sockets and PID files
  www/      http://localhost
```

The web server talks to PHP-FPM through Unix sockets in `run/`. MySQL and Redis also
listen on `run/mysql.sock` and `run/redis.sock`.

## Settings

| File | For |
|---|---|
| `etc/linugon.toml` | ports, listen address, default web server, MySQL version |
| `etc/php/php-8.x/php.ini`, `php-fpm.conf` | PHP |
| `etc/apache/custom/*.conf`, `etc/nginx/custom/*.conf` | the whole web server |
| `etc/apache/custom/DOMAIN.inc`, `etc/nginx/custom/DOMAIN.inc` | one site |
| `etc/mysql/custom/*.cnf`, `etc/redis/custom/*.conf` | MySQL, Redis |

Other files in `etc/` are generated. Restart the service after a change.

## Prebuilt or compiled PHP?

Prebuilt PHP comes from [static-php.dev](https://static-php.dev). It installs in seconds and
includes redis, imagick and swoole. It trails php.net by some patch releases, cannot load
extra extensions such as Xdebug, and has no `pdo_sqlite`. Choose "Compile PHP" in the
installer, or run `linugon php-version 8.4 --build`, for the newest release with
`pdo_sqlite`. Compiled PHP does not include redis, imagick or swoole.

## Uninstall

`linugon uninstall` removes optional services; Apache, PHP and MySQL are locked.
`linugon uninstall --all` removes Linugon but keeps `data/`, `www/` and `etc/`.
Add `--purge` to delete those too.

## Development

```sh
cargo test
cargo clippy --all-targets
scripts/check-comments.sh
scripts/check-changelog.sh
```

Every push must update `docs/changelog.html`; CI checks this.

To release: update `version` in `Cargo.toml`, add its changelog entry, merge to `main`, then tag that commit.

```sh
git tag v0.0.1 && git push origin v0.0.1
```

GitHub Actions then builds both architectures and publishes the release. Service versions
and checksums are pinned in `src/manifest.rs`. The website is `docs/index.html`.
