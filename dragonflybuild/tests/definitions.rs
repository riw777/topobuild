//! The worked examples in definitions.txt: names, wiring, addresses,
//! counts and the bring-up order; and that the global wiring is right at
//! every size.

use std::collections::{BTreeMap, BTreeSet};

use dragonflybuild::sizing::{DragonflySettings, Size};
use dragonflybuild::topology::{self, Node};
use topocore::fabric::{Interface, Topology};
use topocore::plan::Links;
use topocore::settings::Ipv6Prefix;

fn size(a: u32, h: u32, g: Option<u32>) -> Size {
    Size::new(&DragonflySettings {
        routers_per_group: a,
        global_per_router: h,
        groups: g,
    })
    .unwrap()
}

/// The examples' lab: a = 4, h = 2, G = 9 (the default).
fn example() -> Topology {
    topology::topology(&size(4, 2, None), Ipv6Prefix::DEFAULT)
}

fn iface<'a>(t: &'a Topology, router: &str, port: u32) -> &'a Interface {
    t.routers
        .iter()
        .find(|r| r.name == router)
        .unwrap_or_else(|| panic!("no router {router}"))
        .interfaces
        .iter()
        .find(|i| i.port == port)
        .unwrap_or_else(|| panic!("{router} has no port {port}"))
}

/// `a` port `pa` is linked to `b` port `pb`, with these addresses and class.
fn linked(
    t: &Topology,
    (a, pa, ipa): (&str, u32, &str),
    (b, pb, ipb): (&str, u32, &str),
    class: &str,
) {
    let i = iface(t, a, pa);
    assert_eq!(
        (
            i.peer.as_str(),
            i.peer_port,
            i.ipv6.as_str(),
            i.peer_ipv6.as_str(),
            i.class.as_str()
        ),
        (b, pb, ipa, ipb, class),
        "{a} eth{pa:02}"
    );
    let j = iface(t, b, pb);
    assert_eq!((j.peer.as_str(), j.peer_port), (a, pa), "{b} eth{pb:02}");
}

#[test]
fn names_and_device_ids() {
    let r = Node {
        group: 1,
        number: 3,
    };
    assert_eq!((r.name(), r.device_id()), ("dr0103".into(), "0103".into()));
    assert_eq!(
        Node {
            group: 12,
            number: 16
        }
        .name(),
        "dr1216"
    );
    let labels: BTreeMap<_, _> = r.labels().into_iter().collect();
    assert_eq!(labels["role"], "router");
    assert_eq!(labels["group"], "1");
}

#[test]
fn wiring_examples() {
    let t = example();
    // local links
    linked(
        &t,
        ("dr0101", 1, "3fff:1:01:0102::1"),
        ("dr0102", 1, "3fff:1:01:0102::2"),
        "local",
    );
    linked(
        &t,
        ("dr0101", 3, "3fff:1:01:0104::1"),
        ("dr0104", 1, "3fff:1:01:0104::4"),
        "local",
    );
    // global links
    linked(
        &t,
        ("dr0101", 4, "3fff:2:0102::0101"),
        ("dr0204", 5, "3fff:2:0102::0204"),
        "global",
    );
    linked(
        &t,
        ("dr0102", 5, "3fff:2:0105::0102"),
        ("dr0503", 4, "3fff:2:0105::0503"),
        "global",
    );
}

#[test]
fn loopbacks() {
    let r = Node {
        group: 1,
        number: 3,
    };
    assert_eq!(r.loopback_v4().to_string(), "10.10.1.3");
    assert_eq!(r.loopback_v6(&Ipv6Prefix::DEFAULT), "3fff:10:10:0103::0103");
}

/// At every size: each pair of groups has exactly one global link; ports
/// run local 1 .. a - 1 then global, with only the last global ports of a
/// group unused; every address is used once, and each link's ends share
/// a /64.
#[test]
fn every_size() {
    for a in 2u32..=16 {
        for h in 1..=8 {
            let most = (a * h + 1).min(99);
            for g in [2, 3, most.div_ceil(2), most - 1, most] {
                if g < 2 || g * a > 1280 {
                    continue;
                }
                check(&size(a, h, Some(g)));
            }
        }
    }
}

fn check(z: &Size) {
    let t = topology::topology(z, Ipv6Prefix::DEFAULT);
    let what = format!("{z:?}");
    t.validate().unwrap_or_else(|e| panic!("{what}: {e:#}"));
    assert_eq!(t.routers.len() as u32, z.total_routers(), "{what}");
    assert_eq!(
        t.links.len() as u32,
        z.local_links() + z.global_links(),
        "{what}"
    );
    let group = |name: &str| name[2..4].parse::<u32>().unwrap();
    let mut pairs = BTreeSet::new();
    let mut addrs = BTreeSet::new();
    // Global ports in use in a group, counted router by router.
    let mut used: BTreeMap<u32, u32> = BTreeMap::new();
    for r in &t.routers {
        let ports: Vec<u32> = r.interfaces.iter().map(|i| i.port).collect();
        let n = ports.len() as u32;
        assert!(
            n >= z.routers - 1 && n <= z.routers - 1 + z.global,
            "{what} {}",
            r.name
        );
        assert_eq!(ports, (1..=n).collect::<Vec<_>>(), "{what} {}", r.name);
        *used.entry(group(&r.name)).or_default() += n - (z.routers - 1);
        for i in &r.interfaces {
            assert!(addrs.insert(i.ipv6.clone()), "{what}: {} reused", i.ipv6);
            let net = |a: &str| a.split("::").next().unwrap().to_string();
            assert_eq!(net(&i.ipv6), net(&i.peer_ipv6), "{what} {}", r.name);
            let (me, peer) = (group(&r.name), group(&i.peer));
            if i.port < z.routers {
                assert_eq!((i.class.as_str(), me), ("local", peer), "{what}");
            } else {
                assert_eq!(i.class, "global", "{what}");
                assert_ne!(me, peer, "{what}");
                if me < peer {
                    assert!(pairs.insert((me, peer)), "{what}: {me}-{peer} twice");
                }
            }
        }
    }
    assert_eq!(pairs.len() as u32, z.global_links(), "{what}");
    // Every group uses its first G - 1 global ports.
    for (g, n) in used {
        assert_eq!(n, z.global_ports_used(), "{what} group {g}");
    }
}

#[test]
fn plan_order() {
    let t = topology::topology(&size(4, 2, Some(3)), Ipv6Prefix::DEFAULT);
    let steps: Vec<(&str, &str)> = t
        .plan
        .steps
        .iter()
        .map(|s| (s.name.as_str(), s.phase.as_str()))
        .collect();
    assert_eq!(
        steps,
        [
            ("group 1 local", "local"),
            ("group 1 uplinks", "uplinks"),
            ("group 2 local", "local"),
            ("group 2 uplinks", "uplinks"),
            ("group 3 local", "local"),
            ("group 3 uplinks", "uplinks"),
        ]
    );
    let local = &t.plan.steps[2];
    assert_eq!(local.routers.len(), 4);
    assert!(
        local
            .routers
            .iter()
            .all(|r| r.name.starts_with("dr02") && r.links == Links::Classes(vec!["local".into()]))
    );
    assert!(
        t.plan.steps[3]
            .routers
            .iter()
            .all(|r| r.links == Links::All)
    );
    assert_eq!(t.plan.watch, ["dr0101", "dr0304"]);
}
