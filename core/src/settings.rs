//! A lab's settings: lab.yaml in the lab folder.
//!
//! `new` writes it with defaults; `build` reads it. The core reads the
//! settings every topology has (`topology`, `image`, addresses,
//! `management`) and keeps the rest for the topology tool (butterfly:
//! `pods`), which checks them. Command-line flags can override some for a
//! single build.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer};

use crate::clab::DEFAULT_IMAGE;

/// File name of the settings, in the lab folder.
pub const SETTINGS_FILE: &str = "lab.yaml";

/// Longest IPv6 prefix a lab can use. Every address kind (links 1-3,
/// loopbacks 10-11, management 99) is written in the low 8 bits of the
/// second group, so the lab needs the 8 bits below a /24.
pub const MAX_PREFIX_LEN: u8 = 24;

/// The IPv6 block a lab's addresses come from: any /24 or shorter prefix.
/// Only the first /24 of a shorter prefix is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv6Prefix {
    pub addr: Ipv6Addr,
    pub len: u8,
}

impl Ipv6Prefix {
    pub const DEFAULT: Ipv6Prefix = Ipv6Prefix {
        addr: Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0),
        len: MAX_PREFIX_LEN,
    };

    /// First two groups of an address of `kind` (0x00-0xff), written in hex
    /// without leading zeros: kind 0x10 in 3fff::/24 gives "3fff:10";
    /// in 3fff:100::/24 it gives "3fff:110".
    pub fn block(&self, kind: u16) -> String {
        debug_assert!(kind <= 0xff);
        let g = self.addr.segments();
        format!("{:x}:{:x}", g[0], g[1] | kind)
    }
}

impl fmt::Display for Ipv6Prefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.len)
    }
}

impl FromStr for Ipv6Prefix {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let (addr, len) = s
            .split_once('/')
            .with_context(|| format!("{s:?}: expected a prefix like 3fff::/24"))?;
        let addr: Ipv6Addr = addr
            .parse()
            .with_context(|| format!("{s:?}: bad IPv6 address"))?;
        let len: u8 = len
            .parse()
            .with_context(|| format!("{s:?}: bad prefix length"))?;
        if len > MAX_PREFIX_LEN {
            bail!(
                "{s}: a lab needs a /{MAX_PREFIX_LEN} or larger block (prefix length \
                 {MAX_PREFIX_LEN} or less)"
            );
        }
        let host_bits = u128::MAX >> len;
        if u128::from(addr) & host_bits != 0 {
            bail!(
                "{s}: has bits set past /{len} (did you mean {}/{len}?)",
                mask(addr, len)
            );
        }
        Ok(Ipv6Prefix { addr, len })
    }
}

fn mask(addr: Ipv6Addr, len: u8) -> Ipv6Addr {
    let bits = if len == 0 {
        0
    } else {
        u128::MAX << (128 - len)
    };
    Ipv6Addr::from(u128::from(addr) & bits)
}

/// An IPv4 subnet, e.g. 10.99.0.0/16.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Subnet {
    pub addr: Ipv4Addr,
    pub len: u8,
}

impl fmt::Display for Ipv4Subnet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.len)
    }
}

impl FromStr for Ipv4Subnet {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let (addr, len) = s
            .split_once('/')
            .with_context(|| format!("{s:?}: expected a subnet like 10.99.0.0/16"))?;
        let addr: Ipv4Addr = addr
            .parse()
            .with_context(|| format!("{s:?}: bad IPv4 address"))?;
        let len: u8 = len
            .parse()
            .with_context(|| format!("{s:?}: bad prefix length"))?;
        // containerlab needs room for every router plus the gateway.
        if !(8..=22).contains(&len) {
            bail!("{s}: use a /8 to /22 (a lab can have up to 1280 routers)");
        }
        if u32::from(addr) & (u32::MAX >> len) != 0 {
            bail!("{s}: has bits set past /{len}");
        }
        Ok(Ipv4Subnet { addr, len })
    }
}

fn from_str_de<'de, D, T>(d: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr<Err = anyhow::Error>,
{
    let s = String::deserialize(d)?;
    s.parse()
        .map_err(|e: anyhow::Error| serde::de::Error::custom(format!("{e:#}")))
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Settings {
    /// Kind of topology, e.g. `butterfly`: which tool builds the lab.
    pub topology: String,
    pub image: String,
    #[serde(deserialize_with = "from_str_de")]
    pub ipv6_prefix: Ipv6Prefix,
    #[serde(deserialize_with = "from_str_de")]
    pub mgmt_ipv4: Ipv4Subnet,
    /// Connect every router to the management network (eth0). Off means
    /// containerlab's `network-mode: none`: routers have only their
    /// topology links, and are reached with `docker exec`. Labs written
    /// before this setting existed have it on.
    #[serde(default = "default_management")]
    pub management: bool,
    /// Every other setting: the topology tool's own (butterfly: `pods`),
    /// which the tool reads and checks.
    #[serde(flatten)]
    pub tool: serde_norway::Mapping,
}

fn default_management() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            topology: String::new(),
            image: DEFAULT_IMAGE.to_string(),
            ipv6_prefix: Ipv6Prefix::DEFAULT,
            mgmt_ipv4: "10.99.0.0/16".parse().unwrap(),
            management: true,
            tool: serde_norway::Mapping::new(),
        }
    }
}

impl Settings {
    pub fn parse(text: &str) -> Result<Settings> {
        let s: Settings = serde_norway::from_str(text)?;
        s.validate()?;
        Ok(s)
    }

    pub fn validate(&self) -> Result<()> {
        if self.topology.trim().is_empty() {
            bail!("topology: must not be empty");
        }
        if self.image.trim().is_empty() {
            bail!("image: must not be empty");
        }
        Ok(())
    }

    /// The management network's IPv6 subnet: kind 0x99 in the lab's block,
    /// e.g. 3fff:99:99::/48 for 3fff::/24.
    pub fn mgmt_ipv6(&self) -> String {
        format!("{}:99::/48", self.ipv6_prefix.block(0x99))
    }

    /// The tool's settings, read as its own type (`deny_unknown_fields`
    /// there catches misspelled keys).
    pub fn tool_settings<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_norway::from_value(serde_norway::Value::Mapping(self.tool.clone()))
            .with_context(|| format!("in {SETTINGS_FILE}"))
    }

    /// lab.yaml text, with comments, as `new` writes it. The tool gives
    /// the first comment lines (`header`) and the block for its own
    /// settings (`tool_block`, written after `topology:`), and `self.tool`
    /// is not written.
    pub fn to_yaml(&self, header: &str, tool_block: &str) -> String {
        format!(
            "\
{header}
# Kind of topology: the program that builds the lab.
topology: {}
{tool_block}
# FRR container image for every router.
image: {}

# IPv6 block for all of the lab's addresses: any /{MAX_PREFIX_LEN} or larger.
# The default is in 3fff::/20, reserved for documentation (RFC 9637); it
# holds 16 /24s, so labs can each have their own (3fff::/24, 3fff:100::/24,
# ... 3fff:f00::/24).
# The management network uses <block>:99:99::/48 within it.
ipv6_prefix: {}

# IPv4 subnet for the management network (containerlab, eth0 on each
# router). Labs deployed at the same time need different subnets.
mgmt_ipv4: {}

# Connect every router to the management network (true or false).
# Nothing in topobuild needs it: routers are reached with `docker exec`.
# A Linux bridge holds at most {max} ports, so a lab with more than {max}
# routers must set this to false.
management: {}
",
            self.topology,
            self.image,
            self.ipv6_prefix,
            self.mgmt_ipv4,
            self.management,
            max = crate::clab::MAX_MANAGED_ROUTERS,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "# Settings for this lab.\n";
    const TOOL: &str = "\n# Number of pods.\npods: 2\n";

    fn yaml(s: &Settings) -> String {
        s.to_yaml(HEADER, TOOL)
    }

    fn lab() -> Settings {
        let mut s = Settings {
            topology: "butterfly".to_string(),
            ..Default::default()
        };
        s.tool.insert("pods".into(), 2.into());
        s
    }

    #[test]
    fn default_round_trips() {
        let d = lab();
        assert_eq!(Settings::parse(&yaml(&d)).unwrap(), d);
        assert!(yaml(&d).starts_with("# Settings for this lab.\n\n# Kind of topology"));
    }

    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Tool {
        pods: u32,
    }

    #[test]
    fn tool_settings() {
        let s = Settings::parse(&yaml(&lab())).unwrap();
        assert_eq!(s.tool_settings::<Tool>().unwrap(), Tool { pods: 2 });
        let s = Settings::parse(&format!("{}podz: 3\n", yaml(&lab()))).unwrap();
        let e = format!("{:#}", s.tool_settings::<Tool>().unwrap_err());
        assert!(e.contains("podz"), "{e}");
    }

    #[test]
    fn prefixes() {
        let p = |s: &str| s.parse::<Ipv6Prefix>();
        assert_eq!(p("3fff::/24").unwrap(), Ipv6Prefix::DEFAULT);
        assert!(p("3fff::/20").is_ok());
        assert!(p("2001:db8::/16").is_err(), "bits past /16");
        assert!(p("fd00::/8").is_ok());
        let e = format!("{:#}", p("3fff::/32").unwrap_err());
        assert!(e.contains("/24"), "{e}");
        let e = format!("{:#}", p("3fff:1234::/20").unwrap_err());
        assert!(e.contains("3fff:1000::/20"), "{e}");
        assert!(p("3fff::").is_err());
        assert!(p("nonsense/24").is_err());
    }

    #[test]
    fn blocks() {
        let d = Ipv6Prefix::DEFAULT;
        assert_eq!(d.block(0x1), "3fff:1");
        assert_eq!(d.block(0x10), "3fff:10");
        assert_eq!(d.block(0x99), "3fff:99");
        let p: Ipv6Prefix = "3fff:100::/24".parse().unwrap();
        assert_eq!(p.block(0x1), "3fff:101");
        assert_eq!(p.block(0x99), "3fff:199");
        let p: Ipv6Prefix = "fd12:3400::/24".parse().unwrap();
        assert_eq!(p.block(0x10), "fd12:3410");
    }

    #[test]
    fn mgmt() {
        assert_eq!(Settings::default().mgmt_ipv6(), "3fff:99:99::/48");
        let s = Settings {
            ipv6_prefix: "3fff:100::/24".parse().unwrap(),
            ..Default::default()
        };
        assert_eq!(s.mgmt_ipv6(), "3fff:199:99::/48");
    }

    #[test]
    fn management_setting() {
        let on = lab();
        assert!(on.management);
        let off = Settings {
            management: false,
            ..lab()
        };
        let yaml = yaml(&off);
        assert!(yaml.contains("\nmanagement: false\n"), "{yaml}");
        assert_eq!(Settings::parse(&yaml).unwrap(), off);
        // lab.yaml from before the setting existed: management stays on.
        let old: String = self::yaml(&on)
            .lines()
            .filter(|l| !l.starts_with("management:"))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(Settings::parse(&old).unwrap(), on);
        assert!(Settings::parse(&yaml.replace("management: false", "management: maybe")).is_err());
    }

    #[test]
    fn bad_settings_are_explained() {
        let base = yaml(&lab());
        let e = format!(
            "{:#}",
            Settings::parse(&base.replace("3fff::/24", "3fff::/48")).unwrap_err()
        );
        assert!(e.contains("ipv6_prefix") || e.contains("/24"), "{e}");
        assert!(Settings::parse(&base.replace("10.99.0.0/16", "10.99.0.0/24")).is_err());
        assert!(Settings::parse("pods: 2\n").is_err(), "missing settings");
        assert!(Settings::parse(&base.replace("topology: butterfly", "topology: ''")).is_err());
        assert!(base.contains("topology: butterfly"));
    }
}
