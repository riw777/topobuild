//! After the last step of `routing apply`: does every leaf have a route
//! to every other router's IPv6 loopback (and IPv4 loopback, when the sets
//! advertise those)? One `docker exec` per leaf and family (`show ipv6
//! route` / `show ip route`, read here, so the image needs nothing but
//! vtysh).
//!
//! A report, not a pass/fail: a lab may leave routes out on purpose, and
//! routers in a shared AS can't learn each other's loopbacks over eBGP.
//! Leaves are never in a shared AS in the starter sets, so for them every
//! loopback is expected.

use std::collections::BTreeSet;
use std::net::IpAddr;

use serde_json::Value;

use crate::docker::{self, PARALLEL};

/// Loopbacks of which address family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    V6,
    V4,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Family::V6 => "IPv6",
            Family::V4 => "IPv4",
        }
    }

    /// The routers.json field holding the loopback.
    fn field(self) -> &'static str {
        match self {
            Family::V6 => "loopback_v6",
            Family::V4 => "loopback_v4",
        }
    }

    fn host_len(self) -> &'static str {
        match self {
            Family::V6 => "128",
            Family::V4 => "32",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Family::V6 => "vtysh -c 'show ipv6 route'",
            Family::V4 => "vtysh -c 'show ip route'",
        }
    }
}

/// Host routes (/128 or /32) in the FIB learned from a routing protocol
/// (not kernel, connected or local), from `show ipv6 route` or `show ip
/// route`.
///
/// A route is a line starting with its flags ("B>*": protocol code,
/// selected, in the FIB); lines for more next hops start with spaces. A
/// recursive route (eBGP between loopbacks) has no `*` on its own line:
/// the `*` is on the resolved next hops below it.
pub fn routed_loopbacks(text: &str, family: Family) -> BTreeSet<IpAddr> {
    let mut out = BTreeSet::new();
    // The selected route being read, and whether it's in the FIB yet.
    let mut current: Option<(IpAddr, bool)> = None;
    for l in text.lines() {
        let mut words = l.split_whitespace();
        let Some(first) = words.next() else {
            continue;
        };
        if l.starts_with(char::is_whitespace) {
            if let Some((_, fib)) = current.as_mut() {
                *fib |= first.starts_with('*');
            }
            continue;
        }
        if let Some((addr, true)) = current.take() {
            out.insert(addr);
        }
        if !first.contains('>') || first.starts_with(['K', 'C', 'L']) {
            continue;
        }
        current = words
            .next()
            .and_then(|w| w.split_once('/'))
            .filter(|(_, len)| *len == family.host_len())
            .and_then(|(addr, _)| addr.parse().ok())
            .map(|addr| (addr, first.contains('*')));
    }
    if let Some((addr, true)) = current {
        out.insert(addr);
    }
    out
}

/// A leaf missing routes, or that couldn't be asked.
#[derive(Debug, PartialEq, Eq)]
pub struct Short {
    pub leaf: String,
    /// Routers whose loopback it has no route to.
    pub missing: Vec<String>,
    pub error: Option<String>,
}

/// Leaves short of a loopback, given each leaf's routed loopbacks (or why
/// asking failed).
pub fn compare(
    routers: &[Value],
    leaves: &[&Value],
    found: Vec<Result<BTreeSet<IpAddr>, String>>,
    family: Family,
) -> Vec<Short> {
    let loopback = |r: &Value| -> Option<IpAddr> { r[family.field()].as_str()?.parse().ok() };
    leaves
        .iter()
        .zip(found)
        .filter_map(|(leaf, got)| {
            let name = leaf["name"].as_str().unwrap_or_default();
            let (missing, error) = match got {
                Ok(set) => (
                    routers
                        .iter()
                        .filter(|r| r["name"] != leaf["name"])
                        .filter(|r| loopback(r).is_none_or(|a| !set.contains(&a)))
                        .map(|r| r["name"].as_str().unwrap_or_default().to_string())
                        .collect::<Vec<_>>(),
                    None,
                ),
                Err(e) => (Vec::new(), Some(e)),
            };
            (!missing.is_empty() || error.is_some()).then(|| Short {
                leaf: name.to_string(),
                missing,
                error,
            })
        })
        .collect()
}

/// Ask every router in `routers` (as in routers.json) marked `checked`
/// (the leaves). Returns the number asked and those short of a loopback.
pub fn check(routers: &[Value], family: Family) -> (usize, Vec<Short>) {
    let leaves: Vec<&Value> = routers.iter().filter(|r| r["checked"] == true).collect();
    let found = docker::parallel(&leaves, PARALLEL, |leaf| {
        let container = leaf["container"].as_str().unwrap_or_default();
        docker::exec(container, family.command(), docker::SHOW_TIMEOUT)
            .map(|text| routed_loopbacks(&text, family))
            .map_err(|e| format!("{e:#}"))
    });
    let short = compare(routers, &leaves, found, family);
    (leaves.len(), short)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TABLE: &str = "\
Codes: K - kernel route, C - connected, L - local, S - static,
       > - selected route, * - FIB route, q - queued, r - rejected, b - backup

IPv6 unicast VRF default:
K>* ::/0 [0/1024] via 3fff:99:99::1, eth0, weight 1, 01:01:50
C>* 3fff:1:133:101::/64 is directly connected, eth01, weight 1, 01:01:20
L>* 3fff:1:133:101::101/128 is directly connected, eth01, weight 1, 01:01:20
C>* 3fff:10:10:101::101/128 is directly connected, lo, weight 1, 01:01:20
I>* 3fff:10:10:102::102/128 [115/30] via fe80::1, eth01, weight 1, 00:01:00
  *                              via fe80::2, eth02, weight 1, 00:01:00
B>* 3fff:11:11:101::101/128 [20/0] via fe80::1, eth01, weight 1, 00:01:00
B>  3fff:11:11:102::102/128 [20/0] via fe80::1, eth01 inactive, weight 1
I   3fff:11:11:103::103/128 [115/40] via fe80::1, eth01, weight 1
B>* 3fff:20::/64 [20/0] via fe80::1, eth01, weight 1, 00:01:00
";

    #[test]
    fn reads_routed_loopbacks() {
        let got: Vec<String> = routed_loopbacks(TABLE, Family::V6)
            .iter()
            .map(|a| a.to_string())
            .collect();
        assert_eq!(got, ["3fff:10:10:102::102", "3fff:11:11:101::101"]);
    }

    #[test]
    fn finds_what_is_missing() {
        // Loopbacks are padded in routers.json.
        let r = |n: &str, role: &str, lo: &str| json!({"name": n, "role": role, "loopback_v6": lo});
        let routers = vec![
            r("le0101", "leaf", "3fff:10:10:0101::0101"),
            r("le0102", "leaf", "3fff:10:10:0102::0102"),
            r("fa0101", "plane", "3fff:11:11:0101::0101"),
            r("fa0102", "plane", "3fff:11:11:0102::0102"),
        ];
        let leaves: Vec<&Value> = routers[..2].iter().collect();
        let found = vec![
            Ok(routed_loopbacks(TABLE, Family::V6)),
            Err("docker exec in clab-x-le0102 failed".to_string()),
        ];
        let short = compare(&routers, &leaves, found, Family::V6);
        assert_eq!(
            short,
            [
                Short {
                    leaf: "le0101".into(),
                    missing: vec!["fa0102".into()],
                    error: None
                },
                Short {
                    leaf: "le0102".into(),
                    missing: vec![],
                    error: Some("docker exec in clab-x-le0102 failed".into())
                }
            ]
        );
        let all = routed_loopbacks(
            &format!("{TABLE}B>* 3fff:11:11:102::102/128 [20/0] via fe80::1, eth01, weight 1\n"),
            Family::V6,
        );
        assert!(compare(&routers, &leaves[..1], vec![Ok(all)], Family::V6).is_empty());
    }

    /// IPv4 routes over IPv6 next hops (RFC 8950), as `show ip route`
    /// shows them.
    #[test]
    fn reads_ipv4_loopbacks() {
        let table = "\
IPv4 unicast VRF default:
K>* 0.0.0.0/0 [0/0] via 10.99.0.1, eth0, weight 1, 00:10:00
C>* 10.10.1.1/32 is directly connected, lo, weight 1, 00:10:00
L>* 10.10.1.1/32 is directly connected, lo, weight 1, 00:10:00
B>* 10.10.1.33/32 [20/0] via 3fff:1:133:101::133, eth01, weight 1, 00:01:00
B>* 10.10.2.1/32 [20/0] via 3fff:1:133:101::133, eth01, weight 1, 00:01:00
  *                     via 3fff:1:134:101::134, eth02, weight 1, 00:01:00
B>  10.10.2.2/32 [20/0] via 3fff:10:10:133::133 (recursive), weight 1, 00:03:35
  *                       via fe80::a8c1:abff:fe14:e00d, eth01, weight 1, 00:03:35
                        via 3fff:10:10:134::134 (recursive), weight 1, 00:03:35
  *                       via fe80::a8c1:abff:fe00:30ab, eth02, weight 1, 00:03:35
B>  10.10.2.3/32 [20/0] via 3fff:10:10:133::133 (recursive), weight 1, 00:03:35
                          via fe80::1, eth01 inactive, weight 1, 00:03:35
B>* 10.11.1.0/24 [20/0] via 3fff:1:133:101::133, eth01, weight 1, 00:01:00
";
        let got: Vec<String> = routed_loopbacks(table, Family::V4)
            .iter()
            .map(|a| a.to_string())
            .collect();
        // 10.10.2.2: recursive, resolved and installed; 10.10.2.3:
        // recursive, not installed.
        assert_eq!(got, ["10.10.1.33", "10.10.2.1", "10.10.2.2"]);
        assert!(routed_loopbacks(table, Family::V6).is_empty());
        let r = |n: &str, lo: &str| json!({"name": n, "role": "leaf", "loopback_v4": lo});
        let routers = vec![r("le0101", "10.10.1.1"), r("le0201", "10.10.2.1")];
        let leaves: Vec<&Value> = routers[..1].iter().collect();
        let found = vec![Ok(routed_loopbacks(table, Family::V4))];
        assert!(compare(&routers, &leaves, found, Family::V4).is_empty());
    }
}
