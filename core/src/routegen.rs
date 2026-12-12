//! Static route sets in FRR's form, for `routegen` (src/bin/routegen.rs)
//! and for labs: a workload rule in workloads.yaml can name a set in the
//! lab's routes/ folder (see docs/butterflybuild.md, "Static routes on
//! workloads").
//!
//! A set is `count` prefixes in a row, all as long as the first one:
//! 10.100.0.0/24, 10.100.1.0/24, ... Each becomes one line such as
//! `ip route 10.100.0.0/24 blackhole`.

use std::fmt::Write;
use std::net::IpAddr;
use std::str::FromStr;

use anyhow::{Result, bail};

/// A prefix as written: address and length, with no host bits set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefix {
    pub addr: IpAddr,
    pub len: u8,
}

impl FromStr for Prefix {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let Some((a, l)) = s.split_once('/') else {
            bail!("{s:?} is not a prefix (address/length, e.g. 10.100.0.0/24)");
        };
        let addr: IpAddr = a
            .parse()
            .map_err(|_| anyhow::anyhow!("{a:?} is not an IP address"))?;
        let len: u8 = l
            .parse()
            .map_err(|_| anyhow::anyhow!("{l:?} is not a prefix length"))?;
        let bits = bits(addr);
        if len > bits {
            bail!("/{len} is longer than an {} address", family(addr));
        }
        if value(addr) & host_mask(bits, len) != 0 {
            bail!("{s} has host bits set (the prefix would be written differently by FRR)");
        }
        Ok(Prefix { addr, len })
    }
}

fn bits(a: IpAddr) -> u8 {
    if a.is_ipv4() { 32 } else { 128 }
}

fn family(a: IpAddr) -> &'static str {
    if a.is_ipv4() { "IPv4" } else { "IPv6" }
}

fn value(a: IpAddr) -> u128 {
    match a {
        IpAddr::V4(v) => u32::from(v) as u128,
        IpAddr::V6(v) => u128::from(v),
    }
}

fn host_mask(bits: u8, len: u8) -> u128 {
    let host = bits - len;
    if host == 128 {
        u128::MAX
    } else {
        (1u128 << host) - 1
    }
}

fn addr_from(v: u128, ipv4: bool) -> IpAddr {
    if ipv4 {
        IpAddr::V4((v as u32).into())
    } else {
        IpAddr::V6(v.into())
    }
}

/// Where the routes point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextHop {
    /// Dropped (`blackhole`): the usual choice for routes that are only
    /// there to be advertised.
    Blackhole,
    /// Dropped with an ICMP unreachable (`reject`).
    Reject,
    Address(IpAddr),
    Interface(String),
}

impl FromStr for NextHop {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "blackhole" | "Null0" => NextHop::Blackhole,
            "reject" => NextHop::Reject,
            _ => match s.parse::<IpAddr>() {
                Ok(a) => NextHop::Address(a),
                Err(_)
                    if !s.is_empty()
                        && s.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) =>
                {
                    NextHop::Interface(s.to_string())
                }
                Err(_) => bail!(
                    "next hop {s:?}: use blackhole, reject, an IP address or an interface name"
                ),
            },
        })
    }
}

impl std::fmt::Display for NextHop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NextHop::Blackhole => f.write_str("blackhole"),
            NextHop::Reject => f.write_str("reject"),
            NextHop::Address(a) => write!(f, "{a}"),
            NextHop::Interface(i) => f.write_str(i),
        }
    }
}

/// A set of static routes to write.
#[derive(Debug, Clone)]
pub struct RouteSet {
    pub start: Prefix,
    pub count: u64,
    pub next_hop: NextHop,
    /// Route tag (`tag N`), for matching the routes in route-maps.
    pub tag: Option<u32>,
}

impl RouteSet {
    /// The prefixes, in order. Fails if they would run past the end of the
    /// address space.
    pub fn prefixes(&self) -> Result<Vec<Prefix>> {
        let ipv4 = self.start.addr.is_ipv4();
        let bits = bits(self.start.addr);
        if self.count == 0 {
            bail!("count must be at least 1");
        }
        let host = bits - self.start.len;
        let first = value(self.start.addr) >> host.min(127);
        let first = if host == 128 { 0 } else { first };
        // Prefixes of this length in the address space: 2^len.
        if self.start.len == 128 {
            let remaining = u128::MAX - first;
            if (self.count as u128 - 1) > remaining {
                let room = remaining + 1;
                bail!(
                    "{} prefixes of /{} from {}/{} run past the end of the {} address space \
                     (room for {room})",
                    self.count,
                    self.start.len,
                    self.start.addr,
                    self.start.len,
                    family(self.start.addr)
                );
            }
        } else {
            let room = (1u128 << self.start.len) - first;
            if (self.count as u128) > room {
                bail!(
                    "{} prefixes of /{} from {}/{} run past the end of the {} address space \
                     (room for {room})",
                    self.count,
                    self.start.len,
                    self.start.addr,
                    self.start.len,
                    family(self.start.addr)
                );
            }
        }
        Ok((0..self.count as u128)
            .map(|i| Prefix {
                addr: addr_from(if host == 128 { 0 } else { (first + i) << host }, ipv4),
                len: self.start.len,
            })
            .collect())
    }

    /// The routes as FRR config lines (`ip route ...` or `ipv6 route
    /// ...`), one per prefix.
    pub fn render(&self) -> Result<String> {
        if let NextHop::Address(a) = self.next_hop
            && a.is_ipv4()
            && !self.start.addr.is_ipv4()
        {
            bail!("an IPv6 route can't have an IPv4 next hop ({a})");
        }
        let cmd = if self.start.addr.is_ipv4() {
            "ip"
        } else {
            "ipv6"
        };
        let tag = self.tag.map(|t| format!(" tag {t}")).unwrap_or_default();
        let mut out = String::new();
        for p in self.prefixes()? {
            writeln!(
                out,
                "{cmd} route {}/{} {}{tag}",
                p.addr, p.len, self.next_hop
            )
            .expect("writing to a String");
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(start: &str, count: u64) -> RouteSet {
        RouteSet {
            start: start.parse().unwrap(),
            count,
            next_hop: NextHop::Blackhole,
            tag: None,
        }
    }

    #[test]
    fn ipv4_in_a_row() {
        let t = set("10.100.0.0/24", 3).render().unwrap();
        assert_eq!(
            t,
            "ip route 10.100.0.0/24 blackhole\n\
             ip route 10.100.1.0/24 blackhole\n\
             ip route 10.100.2.0/24 blackhole\n"
        );
        // Carries into the next octet.
        let t = set("10.100.255.0/24", 2).render().unwrap();
        assert!(t.ends_with("ip route 10.101.0.0/24 blackhole\n"), "{t}");
        let t = set("192.0.2.254/32", 3).render().unwrap();
        assert!(t.ends_with("ip route 192.0.3.0/32 blackhole\n"), "{t}");
    }

    #[test]
    fn ipv6_and_options() {
        let mut s = set("3fff:f00::/48", 2);
        s.next_hop = "3fff:3:101:17::101".parse().unwrap();
        s.tag = Some(100);
        assert_eq!(
            s.render().unwrap(),
            "ipv6 route 3fff:f00::/48 3fff:3:101:17::101 tag 100\n\
             ipv6 route 3fff:f00:1::/48 3fff:3:101:17::101 tag 100\n"
        );
        // IPv4 routes may use an IPv6 next hop, not the other way round.
        let mut s = set("10.0.0.0/8", 1);
        s.next_hop = "3fff::1".parse().unwrap();
        assert_eq!(s.render().unwrap(), "ip route 10.0.0.0/8 3fff::1\n");
        let mut s = set("3fff::/32", 1);
        s.next_hop = "192.0.2.1".parse().unwrap();
        assert!(s.render().is_err());
        assert_eq!("Null0".parse::<NextHop>().unwrap(), NextHop::Blackhole);
        assert_eq!(
            "eth01".parse::<NextHop>().unwrap(),
            NextHop::Interface("eth01".into())
        );
        assert!("a b".parse::<NextHop>().is_err());
    }

    #[test]
    fn edges() {
        assert_eq!(
            set("0.0.0.0/0", 1).render().unwrap(),
            "ip route 0.0.0.0/0 blackhole\n"
        );
        assert!(set("0.0.0.0/0", 2).prefixes().is_err());
        assert_eq!(set("255.255.255.0/24", 1).prefixes().unwrap().len(), 1);
        let e = set("255.255.255.0/24", 2)
            .prefixes()
            .unwrap_err()
            .to_string();
        assert!(e.contains("room for 1"), "{e}");
        assert_eq!(set("ffff::/128", 1).prefixes().unwrap().len(), 1);
        assert_eq!(
            set("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff/128", 1)
                .prefixes()
                .unwrap()
                .len(),
            1
        );
        let e = set("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff/128", 2)
            .prefixes()
            .unwrap_err()
            .to_string();
        assert!(e.contains("room for 1"), "{e}");
        assert_eq!(
            set("ffff:ffff:ffff:ffff:ffff:ffff:ffff:fffe/128", 2)
                .prefixes()
                .unwrap()
                .len(),
            2
        );
        let e = set("ffff:ffff:ffff:ffff:ffff:ffff:ffff:fffe/128", 3)
            .prefixes()
            .unwrap_err()
            .to_string();
        assert!(e.contains("room for 2"), "{e}");
        assert_eq!(
            set("::/128", 3).prefixes().unwrap()[2].addr.to_string(),
            "::2"
        );
        assert!(set("10.0.0.0/8", 0).prefixes().is_err());
        for bad in [
            "10.100.0.1/24",
            "10.0.0.0",
            "10.0.0.0/33",
            "x/8",
            "3fff::1/64",
        ] {
            assert!(bad.parse::<Prefix>().is_err(), "{bad}");
        }
    }
}
