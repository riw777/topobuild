//! The baseline starter's routing sets: each renders for every router,
//! and ebgp-minimal's AS numbers, sessions and filters follow
//! definitions.txt ("AS Numbers and the Routing Sets").

use dragonflybuild::sizing::DragonflySettings;
use tempfile::TempDir;
use topocore::lab::Lab;
use topocore::routing::{self, RoutingSet};

const SETS: [&str; 2] = ["ebgp-minimal", "isis"];

fn built(tmp: &TempDir, own: &DragonflySettings) -> Lab {
    let root = tmp.path().join("df");
    dragonflybuild::create(&root, "baseline").unwrap();
    let mut lab = Lab::open(&root).unwrap();
    lab.settings = dragonflybuild::settings(own);
    let topo = dragonflybuild::topology::topology(
        &dragonflybuild::size(&lab.settings).unwrap(),
        lab.settings.ipv6_prefix,
    );
    lab.build(&topo, &lab.settings).unwrap();
    lab
}

fn render(lab: &Lab, set: &str, vars: &[&str]) -> Vec<routing::Rendered> {
    let set = RoutingSet::open(lab, set).unwrap();
    let o: Vec<_> = vars
        .iter()
        .map(|v| routing::parse_override(v).unwrap())
        .collect();
    routing::render(lab, &[set], &o).unwrap()
}

/// The routing set's part of a router's config.
fn part<'a>(r: &'a [routing::Rendered], name: &str, set: &str) -> &'a str {
    let text = &r.iter().find(|x| x.router == name).unwrap().text;
    text.split(&format!("! routing set: {set}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("{name}: no {set} part"))
}

fn count(text: &str, pat: &str) -> usize {
    text.matches(pat).count()
}

#[test]
fn every_set_renders() {
    for own in [
        DragonflySettings::default(),
        DragonflySettings {
            routers_per_group: 2,
            global_per_router: 1,
            groups: None,
        },
        DragonflySettings {
            routers_per_group: 6,
            global_per_router: 3,
            groups: Some(5),
        },
    ] {
        let tmp = TempDir::new().unwrap();
        let lab = built(&tmp, &own);
        let routers = dragonflybuild::size(&lab.settings).unwrap().total_routers() as usize;
        assert_eq!(routing::list(&lab).unwrap(), SETS);
        for set in SETS {
            assert_eq!(render(&lab, set, &[]).len(), routers, "{set} {own:?}");
        }
    }
}

#[test]
fn ebgp_minimal() {
    let tmp = TempDir::new().unwrap();
    let lab = built(&tmp, &DragonflySettings::default());
    let r = render(&lab, "ebgp-minimal", &[]);
    // dr0102: group 1; local peers dr0101, dr0103, dr0104; global peers
    // dr0403 and dr0503 (canonical IPv6 in rendered configs).
    let dr = part(&r, "dr0102", "ebgp-minimal");
    assert!(
        dr.contains("router bgp 65005.100 as-notation dot\n"),
        "{dr}"
    );
    for local in ["3fff:1:1:102::1", "3fff:1:1:203::3", "3fff:1:1:204::4"] {
        assert!(
            dr.contains(&format!(" neighbor {local} remote-as internal\n")),
            "{dr}"
        );
        assert_eq!(
            count(dr, &format!("  neighbor {local} next-hop-self\n")),
            2,
            "{dr}"
        );
        assert!(!dr.contains(&format!("{local} route-map")), "{dr}");
    }
    for (global, asn) in [
        ("3fff:2:104::403", "65005.400"),
        ("3fff:2:105::503", "65005.500"),
    ] {
        assert!(
            dr.contains(&format!(" neighbor {global} remote-as {asn}\n")),
            "{dr}"
        );
        assert_eq!(
            count(
                dr,
                &format!("  neighbor {global} route-map to-global out\n")
            ),
            2,
            "{dr}"
        );
        assert!(!dr.contains(&format!("{global} next-hop-self")), "{dr}");
    }
    assert!(
        dr.contains("bgp as-path access-list own-group seq 5 permit ^$\n"),
        "{dr}"
    );
    assert!(
        dr.contains("route-map to-global permit 10\n match as-path own-group\n"),
        "{dr}"
    );
    assert!(
        dr.contains("  network 10.10.1.2/32\n")
            && dr.contains("  network 3fff:10:10:102::102/128\n")
    );
    // Two-digit groups.
    let tmp = TempDir::new().unwrap();
    let lab = built(
        &tmp,
        &DragonflySettings {
            routers_per_group: 4,
            global_per_router: 4,
            groups: None,
        },
    );
    let r = render(&lab, "ebgp-minimal", &[]);
    let dr = part(&r, "dr1701", "ebgp-minimal");
    assert!(
        dr.contains("router bgp 65005.1700 as-notation dot\n"),
        "{dr}"
    );
    assert!(dr.contains("remote-as 65005.100\n"), "{dr}");
}

#[test]
fn knobs() {
    let tmp = TempDir::new().unwrap();
    let lab = built(&tmp, &DragonflySettings::default());
    let r = render(&lab, "ebgp-minimal", &["ipv4_loopbacks=false"]);
    let dr = part(&r, "dr0101", "ebgp-minimal");
    assert!(
        !dr.contains("ipv4 unicast") && !dr.contains("extended-nexthop"),
        "{dr}"
    );
    assert!(dr.contains("address-family ipv6 unicast"), "{dr}");
    // No workloads: bmp does nothing.
    let r = render(&lab, "ebgp-minimal", &["bmp=true"]);
    assert!(!part(&r, "dr0101", "ebgp-minimal").contains("bmp"));
}
