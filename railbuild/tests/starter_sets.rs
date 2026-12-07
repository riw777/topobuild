//! The baseline starter's routing sets: each renders for every router of
//! each variant, and the eBGP sets' AS numbers and NIC filters follow
//! definitions.txt ("AS Numbers and the eBGP Sets").

use railbuild::sizing::RailSettings;
use tempfile::TempDir;
use topocore::lab::Lab;
use topocore::routing::{self, RoutingSet};

const SETS: [&str; 5] = [
    "ebgp-0-unique-as",
    "ebgp-1-fabric-as",
    "ebgp-2-nic-filter",
    "ebgp-x-group-as",
    "isis",
];

fn rail(g: u32, s: u32, r: u32, p: u32, u: u32, links: Option<bool>) -> RailSettings {
    RailSettings {
        groups: g,
        servers_per_group: s,
        nics_per_server: r,
        planes: p,
        fabric_per_plane: u,
        server_links: links,
    }
}

fn built(tmp: &TempDir, own: &RailSettings) -> Lab {
    let root = tmp.path().join("rail");
    railbuild::create(&root, "baseline").unwrap();
    let mut lab = Lab::open(&root).unwrap();
    lab.settings = railbuild::settings(own);
    let topo = railbuild::topology::topology(
        &railbuild::size(&lab.settings).unwrap(),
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

fn asn(text: &str) -> &str {
    text.lines()
        .find_map(|l| l.strip_prefix("router bgp "))
        .unwrap()
        .trim_end_matches(" as-notation dot")
}

#[test]
fn every_set_renders_for_every_variant() {
    for own in [
        RailSettings::default(),
        rail(2, 4, 2, 1, 2, Some(true)),
        rail(1, 4, 4, 2, 0, None),
    ] {
        let tmp = TempDir::new().unwrap();
        let lab = built(&tmp, &own);
        let routers = railbuild::size(&lab.settings).unwrap().routers() as usize;
        assert_eq!(routing::list(&lab).unwrap(), SETS);
        for set in SETS {
            assert_eq!(render(&lab, set, &[]).len(), routers, "{set} {own:?}");
        }
    }
}

#[test]
fn as_numbers() {
    let tmp = TempDir::new().unwrap();
    let lab = built(&tmp, &RailSettings::default());
    // (set, fa0204, sp2024, le01031)
    for (set, fa, sp) in [
        ("ebgp-0-unique-as", "65001.2040", "65002.2024"),
        ("ebgp-1-fabric-as", "65001.2000", "65002.2024"),
        ("ebgp-2-nic-filter", "65001.2000", "65002.2024"),
        ("ebgp-x-group-as", "65001.2000", "65002.2020"),
    ] {
        let r = render(&lab, set, &[]);
        assert_eq!(asn(part(&r, "fa0204", set)), fa, "{set}");
        assert_eq!(asn(part(&r, "sp2024", set)), sp, "{set}");
        assert_eq!(asn(part(&r, "le01031", set)), "65003.1031", "{set}");
        // the NIC's peers: sp1011 and sp2011 on eth01 and eth02
        let le = part(&r, "le01031", set);
        let sp1011 = if set == "ebgp-x-group-as" {
            "65002.1010"
        } else {
            "65002.1011"
        };
        assert!(
            le.contains(&format!(
                " neighbor 3fff:1:1011:103::1011 remote-as {sp1011}\n"
            )),
            "{set}:\n{le}"
        );
        // AS numbers are unique where the set says so
        let fabric: std::collections::BTreeSet<&str> = r
            .iter()
            .filter(|x| x.router.starts_with("fa"))
            .map(|x| asn(part(&r, &x.router, set)))
            .collect();
        assert_eq!(
            fabric.len(),
            if set == "ebgp-0-unique-as" { 8 } else { 2 },
            "{set}"
        );
        let nics: std::collections::BTreeSet<&str> = r
            .iter()
            .filter(|x| x.router.starts_with("le"))
            .map(|x| asn(part(&r, &x.router, set)))
            .collect();
        assert_eq!(nics.len(), 64, "{set}");
    }
}

#[test]
fn nic_filter() {
    let tmp = TempDir::new().unwrap();
    // rail-only: server links on by default
    let lab = built(&tmp, &rail(1, 4, 4, 1, 0, None));
    for set in ["ebgp-0-unique-as", "ebgp-1-fabric-as"] {
        let le = part(&render(&lab, set, &[]), "le01011", set).to_string();
        assert!(!le.contains("route-map"), "{set}:\n{le}");
    }
    for set in ["ebgp-2-nic-filter", "ebgp-x-group-as"] {
        let r = render(&lab, set, &[]);
        let le = part(&r, "le01011", set);
        // eth01 to sp1011 (rail), eth02 to le01012 (server link)
        let rail = "3fff:1:1011:101::1011";
        let mate = "3fff:3:101:12::2";
        for af in ["ipv4", "ipv6"] {
            let block = le
                .split(&format!(" address-family {af} unicast\n"))
                .nth(1)
                .unwrap();
            let block = block.split(" exit-address-family").next().unwrap();
            assert!(
                block.contains(&format!("  neighbor {rail} route-map to-rail out\n")),
                "{set} {af}:\n{block}"
            );
            assert!(
                block.contains(&format!("  neighbor {mate} route-map from-mate in\n")),
                "{set} {af}"
            );
            assert!(
                block.contains(&format!("  neighbor {mate} route-map to-mate out\n")),
                "{set} {af}"
            );
        }
        assert!(le.contains("bgp as-path access-list local-only seq 5 permit ^$\n"));
        // rail switches have no filter
        assert!(!part(&r, "sp1011", set).contains("route-map"), "{set}");

        // server_links=false: no sessions on server links
        let r = render(&lab, set, &["server_links=false"]);
        let le = part(&r, "le01011", set);
        assert!(le.contains(rail) && !le.contains(mate), "{set}:\n{le}");
    }
}

#[test]
fn ipv4_loopbacks_knob() {
    let tmp = TempDir::new().unwrap();
    let lab = built(&tmp, &RailSettings::default());
    let set = "ebgp-2-nic-filter";
    let le = part(&render(&lab, set, &[]), "le01031", set).to_string();
    assert!(le.contains("  network 10.1.3.1/32\n") && le.contains("capability extended-nexthop"));
    let le = part(
        &render(&lab, set, &["ipv4_loopbacks=false"]),
        "le01031",
        set,
    )
    .to_string();
    assert!(
        !le.contains("ipv4 unicast") && !le.contains("extended-nexthop"),
        "{le}"
    );
}
