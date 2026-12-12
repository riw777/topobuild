//! The worked examples in definitions.txt: names, wiring, addresses,
//! counts and the bring-up order.

use std::collections::{BTreeMap, BTreeSet};

use railbuild::sizing::{RailSettings, Size};
use railbuild::topology::{self, Node};
use topocore::fabric::{Interface, Topology};
use topocore::plan::Links;
use topocore::settings::Ipv6Prefix;

fn size(g: u32, s: u32, r: u32, p: u32, u: u32, server_links: Option<bool>) -> Size {
    Size::new(&RailSettings {
        groups: g,
        servers_per_group: s,
        nics_per_server: r,
        planes: p,
        fabric_per_plane: u,
        server_links,
    })
    .unwrap()
}

/// The examples' lab: S = 8, R = 4, P = 2 (the default), server links on.
fn example() -> Topology {
    topology::topology(&size(2, 8, 4, 2, 4, Some(true)), Ipv6Prefix::DEFAULT)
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
    let nic = Node::Nic {
        group: 1,
        server: 3,
        rail: 1,
    };
    assert_eq!(
        (nic.name(), nic.device_id()),
        ("le01031".into(), "01031".into())
    );
    assert_eq!(
        Node::Spine {
            plane: 1,
            group: 1,
            rail: 1
        }
        .name(),
        "sp1011"
    );
    assert_eq!(
        Node::Spine {
            plane: 2,
            group: 3,
            rail: 4
        }
        .name(),
        "sp2034"
    );
    let fa = Node::Fabric {
        plane: 1,
        number: 1,
    };
    assert_eq!(
        (fa.name(), fa.device_id()),
        ("fa0101".into(), "0101".into())
    );

    let labels: BTreeMap<_, _> = nic.labels().into_iter().collect();
    assert_eq!(labels["role"], "leaf");
    assert_eq!(labels["server"], "0103");
    assert_eq!(labels["rail"], "1");
}

#[test]
fn wiring_examples() {
    let t = example();
    // NIC to rail switch
    linked(
        &t,
        ("le01031", 1, "3fff:1:1011:0103::0103:1"),
        ("sp1011", 3, "3fff:1:1011:0103::1011"),
        "rail",
    );
    linked(
        &t,
        ("le01031", 2, "3fff:1:2011:0103::0103:1"),
        ("sp2011", 3, "3fff:1:2011:0103::2011"),
        "rail",
    );
    // rail switch to fabric
    linked(
        &t,
        ("sp1011", 9, "3fff:2:1011:0101::1011"),
        ("fa0101", 1, "3fff:2:1011:0101::0101"),
        "uplink",
    );
    linked(
        &t,
        ("sp1023", 10, "3fff:2:1023:0102::1023"),
        ("fa0102", 7, "3fff:2:1023:0102::0102"),
        "uplink",
    );
    // server links
    linked(
        &t,
        ("le01031", 3, "3fff:3:0103:12::1"),
        ("le01032", 3, "3fff:3:0103:12::2"),
        "server",
    );
    linked(
        &t,
        ("le01031", 5, "3fff:3:0103:14::1"),
        ("le01034", 3, "3fff:3:0103:14::4"),
        "server",
    );
}

#[test]
fn loopbacks() {
    let p = Ipv6Prefix::DEFAULT;
    for (node, v4, v6) in [
        (
            Node::Nic {
                group: 1,
                server: 3,
                rail: 1,
            },
            "10.1.3.1",
            "3fff:10:10:0103::1",
        ),
        (
            Node::Spine {
                plane: 2,
                group: 3,
                rail: 4,
            },
            "10.22.3.4",
            "3fff:11:11:2034::2034",
        ),
        (
            Node::Fabric {
                plane: 1,
                number: 1,
            },
            "10.30.1.1",
            "3fff:12:12:0101::0101",
        ),
    ] {
        assert_eq!(node.loopback_v4().to_string(), v4);
        assert_eq!(node.loopback_v6(&p), v6);
    }
}

/// Counts, ports per device, and that every port and address is used once.
#[test]
fn counts_and_ports() {
    for (z, links) in [
        // G S R P U: NIC-rail + rail-fabric (+ server links)
        (size(2, 8, 4, 2, 4, None), 2 * 8 * 4 * 2 + 2 * 2 * 4 * 4),
        (size(2, 8, 4, 2, 4, Some(true)), 128 + 64 + 2 * 8 * 6),
        (size(4, 16, 4, 1, 8, None), 256 + 16 * 8),
        (size(1, 32, 8, 1, 0, None), 256 + 32 * 28),
        (size(1, 4, 1, 3, 0, None), 12),
        // Group 11, server 11, plane 1: server_id ("1111") == spine device_id ("1111")
        (size(11, 11, 1, 1, 1, None), 11 * 11 + 11),
    ] {
        let t = topology::topology(&z, Ipv6Prefix::DEFAULT);
        t.validate().unwrap();
        assert_eq!(t.routers.len() as u32, z.routers());
        assert_eq!(t.links.len() as u32, links, "{z:?}");
        let mut addrs = BTreeSet::new();
        for r in &t.routers {
            let want = match r.role.as_str() {
                "leaf" => z.nic_ports(),
                "spine" => z.servers + z.fabric,
                _ => z.groups * z.rails,
            };
            let ports: Vec<u32> = r.interfaces.iter().map(|i| i.port).collect();
            assert_eq!(ports, (1..=want).collect::<Vec<_>>(), "{}", r.name);
            for i in &r.interfaces {
                assert!(addrs.insert(i.ipv6.clone()), "{} reused", i.ipv6);
            }
        }
        // Each link's two ends are in one /64.
        for r in &t.routers {
            for i in &r.interfaces {
                let net = |a: &str| a.split("::").next().unwrap().to_string();
                assert_eq!(net(&i.ipv6), net(&i.peer_ipv6), "{} {}", r.name, i.port);
            }
        }
    }
}

#[test]
fn plan_order() {
    let t = example();
    let steps: Vec<(&str, &str)> = t
        .plan
        .steps
        .iter()
        .map(|s| (s.name.as_str(), s.phase.as_str()))
        .collect();
    assert_eq!(
        steps,
        [
            ("fabric", ""),
            ("group 1 rails", "rails"),
            ("group 1 uplinks", "uplinks"),
            ("group 2 rails", "rails"),
            ("group 2 uplinks", "uplinks"),
        ]
    );
    let rails = &t.plan.steps[1];
    // 32 NICs, 8 rail switches (rail links only)
    assert_eq!(rails.routers.len(), 40);
    let sp = rails.routers.iter().find(|r| r.name == "sp1011").unwrap();
    assert_eq!(sp.links, Links::Classes(vec!["rail".into()]));
    assert_eq!(t.plan.watch, ["le01011", "le02084", "fa0101", "fa0204"]);

    // Rail-only: no fabric step, no uplinks phase; spines bring all links.
    let t = topology::topology(&size(1, 4, 2, 2, 0, None), Ipv6Prefix::DEFAULT);
    let names: Vec<&str> = t.plan.steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["group 1 rails"]);
    assert!(
        t.plan.steps[0]
            .routers
            .iter()
            .all(|r| r.links == Links::All)
    );
    assert_eq!(t.plan.watch, ["le01011", "le01042", "sp1011", "sp2012"]);

    // Every router is brought up somewhere.
    let t = example();
    let mut seen = BTreeSet::new();
    for s in &t.plan.steps {
        seen.extend(s.routers.iter().map(|r| r.name.clone()));
    }
    assert_eq!(seen.len(), t.routers.len());
}
