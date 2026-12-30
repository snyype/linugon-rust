//! Pinned service versions and checksums.

pub struct Archive {
    pub url: &'static str,
    pub sha256: &'static str,
}

pub const ARCH: &str = std::env::consts::ARCH;

pub const APACHE_VERSION: &str = "2.4.72";
pub const APACHE: Archive = Archive {
    url: "https://archive.apache.org/dist/httpd/httpd-2.4.72.tar.gz",
    sha256: "4eafe4aeb1066a1b070c50752524be8ab2a4fad82958148035bc0d05fcce1eb9",
};
pub const APR: Archive = Archive {
    url: "https://archive.apache.org/dist/apr/apr-1.7.6.tar.gz",
    sha256: "6a10e7f7430510600af25fabf466e1df61aaae910bf1dc5d10c44a4433ccc81d",
};
pub const APR_UTIL: Archive = Archive {
    url: "https://archive.apache.org/dist/apr/apr-util-1.6.6.tar.gz",
    sha256: "acd5f38440eda830e40c4fe35c2a6b8119493cfdba9c9d73d985c317beb4e4f8",
};

pub const NGINX_VERSION: &str = "1.30.9";
pub const NGINX: Archive = Archive {
    url: "https://nginx.org/download/nginx-1.30.9.tar.gz",
    sha256: "ac9d2bdee6da1f98e12eedf25775048dab2ca2253a4979f54f0402eaaf414039",
};

pub const REDIS_VERSION: &str = "8.12.2";
pub const REDIS: Archive = Archive {
    url: "https://download.redis.io/releases/redis-8.12.2.tar.gz",
    sha256: "4e8d8d5d9922eff2357a1c091bf1dc88438c3cded5dd1a826b38d0a8dd667c00",
};

pub const MYSQL_DEFAULT: &str = "8.4";

pub struct MysqlBuild {
    pub branch: &'static str,
    pub version: &'static str,
    x86_64: &'static str,
    aarch64: &'static str,
}

impl MysqlBuild {
    pub fn url(&self) -> String {
        // Oracle publishes no "minimal" archive for ARM.
        let kind = if ARCH == "x86_64" { "-minimal" } else { "" };
        format!(
            "https://cdn.mysql.com/Downloads/MySQL-{}/mysql-{}-linux-glibc2.28-{ARCH}{kind}.tar.xz",
            self.branch, self.version
        )
    }
    pub fn sha256(&self) -> Option<&'static str> {
        match ARCH {
            "x86_64" => Some(self.x86_64),
            "aarch64" => Some(self.aarch64),
            _ => None,
        }
    }
}

/// Official MySQL long-term releases, oldest first.
pub const MYSQL: [MysqlBuild; 2] = [
    MysqlBuild {
        branch: "8.4",
        version: "8.4.13",
        x86_64: "5dfbb764f731df40ef9e4f5d69aed32bdac8ba1af20bd96b7d40a942d83d4ed2",
        aarch64: "6531bb50f64c986a2abdab6b647cbd553e8740b3e5d3867f5415e33568879fc9",
    },
    MysqlBuild {
        branch: "9.7",
        version: "9.7.4.1",
        x86_64: "ff0efe8e5eb17d9f1b59efcac34bb6037c98244e32d61624d1b4eb20f9ea676c",
        aarch64: "4b0a499acb6bc7761ad507f92ea3b0e2d0e2872c23a284f9e8a8586911f9315a",
    },
];

/// Supported PHP branches, oldest first.
pub const PHP_BRANCHES: [&str; 4] = ["8.2", "8.3", "8.4", "8.5"];
pub const PHP_DEFAULT: &str = "8.5";

pub struct PhpBuild {
    pub branch: &'static str,
    pub version: &'static str,
    /// Checksums of [cli, fpm].
    x86_64: [&'static str; 2],
    aarch64: [&'static str; 2],
}

impl PhpBuild {
    pub fn url(&self, sapi: &str) -> String {
        format!(
            "https://dl.static-php.dev/static-php-cli/bulk/php-{}-{sapi}-linux-{ARCH}.tar.gz",
            self.version
        )
    }
    /// Checksums as (cli, fpm).
    pub fn sha256(&self) -> Option<(&'static str, &'static str)> {
        match ARCH {
            "x86_64" => Some((self.x86_64[0], self.x86_64[1])),
            "aarch64" => Some((self.aarch64[0], self.aarch64[1])),
            _ => None,
        }
    }
}

/// Prebuilt static PHP from static-php.dev.
pub const PHP: [PhpBuild; 4] = [
    PhpBuild {
        branch: "8.2",
        version: "8.2.32",
        x86_64: [
            "866532d2b463ff256d063432d529e966cc53e4a039109ccbfc4ee4dc51d649f1",
            "e324b63d961bedb7273c1a3585f9b209cc1e057016056ed34b8bb1b32526db3e",
        ],
        aarch64: [
            "e94cc88f535f4e20a931093bbd36aa74b1b48f4121954aa6d7310912a8aad26e",
            "d16bd173d30d8d8d663146bddc785d4350f584d5ce105c52f0a0c85305ba5e51",
        ],
    },
    PhpBuild {
        branch: "8.3",
        version: "8.3.32",
        x86_64: [
            "7928396c17aabcd5bb074fe82e07b4cb693c6d04360a4415799a143a9f9686c6",
            "02964d89c54810471c35bbd3877e1a420693305cb2e33aab18636d0db29ff7bc",
        ],
        aarch64: [
            "4c29858ecfa30d93e854d17494f422b593afa6da8ec80ae979191e69604dc955",
            "f0d50fa3d8c5114a93cef02b44a1c01642018bc1dab96644d29ef2d1034eb624",
        ],
    },
    PhpBuild {
        branch: "8.4",
        version: "8.4.23",
        x86_64: [
            "5fa2b5f1cc9d7f79b19718926b4f4f0bb6949db52073b2fabf8ae52de3993af5",
            "40e341db82e5e90450122462aa6038fe653b63da951c1da1f10b15d0da4a26a0",
        ],
        aarch64: [
            "1faabbea9c500daab9ba202cb75ea9876191a2a8f902244e9d0464addb9b55b1",
            "8ca6b8d44f12f981cdd96b5aa31f6bf5373a89d201a4a49ed0feb5f242631dec",
        ],
    },
    PhpBuild {
        branch: "8.5",
        version: "8.5.8",
        x86_64: [
            "bfaa12e0f6f5788259bc20d0d3f08e1e851bce7f05d43e38fb77041e12a32663",
            "d2a5c031ae23a72b97ed5ab739bd5b8fe75dd09754d2f406a9216b7d7c8311d8",
        ],
        aarch64: [
            "86ea1fe2f6d2415eff78c2e0bcb479b221d5637c89d72e19809b65c4c0527c27",
            "4bd94d191f1f8f620a1ca76236f679d2e2491ecfa987036fc6d7a7c08e663f3b",
        ],
    },
];
