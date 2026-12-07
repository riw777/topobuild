//! Checks on the routing sets shipped with the starters
//! (starters/<starter>/routing/). Kept separate from the program's tests
//! (tests/routing.rs) so sets can be added and changed freely: what must
//! hold for every set is that it is copied into new labs and renders for
//! every router. The eBGP sets' AS numbers are checked too, because they
//! come from definitions.txt.
//!
//! Whether a set's routing actually works is checked on a deployed lab by
//! tests/live.py, which `cargo test` doesn't run.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use butterflybuild::sizing::Sizing;
use butterflybuild::starters::STARTERS;
use butterflybuild::topology::Topology;
use tempfile::TempDir;
use topocore::lab::Lab;
use topocore::routing::{self, RoutingSet};

fn new_lab(starter: &str, pods: u32) -> (TempDir, Lab) {
    let tmp = TempDir::new().unwrap();
    let lab = butterflybuild::create(&tmp.path().join("st"), starter).unwrap();
    let topo = Topology::with_prefix(Sizing::from_pods(pods).unwrap(), lab.settings.ipv6_prefix);
    lab.build(&butterflybuild::butterfly::fabric(&topo), &lab.settings)
        .unwrap();
    (tmp, lab)
}

fn render(lab: &Lab, set: &str) -> Vec<routing::Rendered> {
    let set = RoutingSet::open(lab, set).unwrap_or_else(|e| panic!("{set}: {e:#}"));
    routing::render(lab, &[set], &[]).unwrap_or_else(|e| panic!("{e:#}"))
}

/// Files of every set in a starter's routing/ folder: {set: {file: text}}.
fn sets_on_disk(dir: &Path) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for set in entries {
        let set = set.unwrap();
        let files = fs::read_dir(set.path())
            .unwrap()
            .map(|f| {
                let f = f.unwrap();
                (
                    f.file_name().into_string().unwrap(),
                    fs::read_to_string(f.path()).unwrap(),
                )
            })
            .collect();
        out.insert(set.file_name().into_string().unwrap(), files);
    }
    out
}

/// A new lab gets exactly the starter's routing sets, as they are in the
/// repository.
#[test]
fn new_labs_get_the_starters_sets() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("starters");
    for s in STARTERS {
        let (_tmp, lab) = new_lab(s.name, 2);
        let want = sets_on_disk(&repo.join(s.name).join(routing::ROUTING_DIR));
        let got = sets_on_disk(&lab.root.join(routing::ROUTING_DIR));
        assert_eq!(got, want, "starter {}", s.name);
        assert_eq!(
            routing::list(&lab).unwrap(),
            want.keys().cloned().collect::<Vec<_>>()
        );
    }
}

/// Every set in every starter loads, has a description, and renders for
/// every router, at the smallest size and one with more planes.
#[test]
fn every_set_renders() {
    for s in STARTERS {
        for pods in [2, 5] {
            let (_tmp, lab) = new_lab(s.name, pods);
            for name in routing::list(&lab).unwrap() {
                let set = RoutingSet::open(&lab, &name).unwrap();
                assert!(
                    !set.file.description.is_empty(),
                    "{}/{name}: no description",
                    s.name
                );
                let r = render(&lab, &name);
                let routers = Sizing::from_pods(pods).unwrap().total_routers() as usize;
                assert_eq!(r.len(), routers, "{}/{name}", s.name);
                for x in &r {
                    assert!(
                        x.text.contains(&format!("! routing set: {name}\n")),
                        "{}/{name}: {}",
                        s.name,
                        x.router
                    );
                }
            }
        }
    }
}

/// AS numbers in the baseline eBGP sets (definitions.txt, dotted form):
/// each stage of hunt reduction puts more routers in a shared AS; stage 3
/// adds the leaves' outbound ^$ filter. Every neighbor's remote-as is the
/// AS that neighbor is configured with.
#[test]
fn ebgp_as_numbers() {
    let (_tmp, lab) = new_lab("baseline", 2);
    let asn = |r: &[routing::Rendered], name: &str| -> String {
        let t = &r.iter().find(|x| x.router == name).unwrap().text;
        let line = t.lines().find(|l| l.starts_with("router bgp ")).unwrap();
        line.split_whitespace().nth(2).unwrap().to_string()
    };
    let routers = [
        "le0101", "le0216", "sp0133", "sp0134", "sp0248", "fa0101", "fa0116",
    ];
    let own = [
        "65003.1010",
        "65003.2160",
        "65002.1330",
        "65002.1340",
        "65002.2480",
    ];
    let pod_spines = [
        "65003.1010",
        "65003.2160",
        "65002.1000",
        "65002.1000",
        "65002.2000",
    ];
    let cases: [(&str, [&str; 5], [&str; 2]); 5] = [
        ("ebgp-0-unique-as", own, ["65001.1010", "65001.1160"]),
        (
            "ebgp-1-pod-spine-as",
            pod_spines,
            ["65001.1010", "65001.1160"],
        ),
        ("ebgp-2-plane-as", pod_spines, ["65001.1000", "65001.1000"]),
        (
            "ebgp-3-leaf-filter",
            pod_spines,
            ["65001.1000", "65001.1000"],
        ),
        (
            "ebgp-overlay-spines",
            pod_spines,
            ["65001.1000", "65001.1000"],
        ),
    ];
    for (set, pod, plane) in cases {
        let r = render(&lab, set);
        let want: Vec<&str> = pod.iter().chain(&plane).copied().collect();
        for (router, want) in routers.iter().zip(want) {
            assert_eq!(asn(&r, router), want, "{set} {router}");
        }

        let mut owner = HashMap::new();
        for x in &r {
            for l in x.text.lines().filter(|l| l.starts_with(" ipv6 address ")) {
                let addr = l
                    .split_whitespace()
                    .nth(2)
                    .unwrap()
                    .split('/')
                    .next()
                    .unwrap();
                owner.insert(addr.to_string(), x.router.clone());
            }
        }
        let mut sessions = 0;
        for x in &r {
            for l in x.text.lines().filter(|l| l.contains(" remote-as ")) {
                let w: Vec<&str> = l.split_whitespace().collect();
                let peer = &owner[w[1]];
                assert_eq!(w[3], asn(&r, peer), "{set} {} -> {peer}", x.router);
                sessions += 1;
            }
        }
        assert_eq!(sessions, 2 * 1024, "{set}: one session per link end");

        let leaf = &r.iter().find(|x| x.router == "le0101").unwrap().text;
        let spine = &r.iter().find(|x| x.router == "sp0133").unwrap().text;
        assert_eq!(
            leaf.contains("route-map local-only out"),
            matches!(set, "ebgp-3-leaf-filter" | "ebgp-overlay-spines"),
            "{set}"
        );
        assert!(!spine.contains("local-only"), "{set}: only leaves filter");
    }
}

/// ebgp-overlay-spines: sessions between IPv6 loopbacks (one per link,
/// both ends), never link addresses; leaves advertise their workload
/// block. It goes on top of an IS-IS set: alone it gets a warning.
#[test]
fn overlay_peers_loopbacks() {
    let (_tmp, lab) = new_lab("baseline", 2);
    let open = |n: &str| RoutingSet::open(&lab, n).unwrap();
    let alone = [open("ebgp-overlay-spines")];
    assert_eq!(routing::stacking_warnings(&alone).len(), 1);
    let stacked = [open("isis"), open("ebgp-overlay-spines")];
    assert!(routing::stacking_warnings(&stacked).is_empty());
    let tuned = [open("isis-tuned"), open("ebgp-overlay-spines")];
    assert!(routing::stacking_warnings(&tuned).is_empty());

    let r = routing::render(&lab, &stacked, &[]).unwrap();
    let inv: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(lab.build_dir().join("routers.json")).unwrap())
            .unwrap();
    let loopbacks: HashMap<std::net::Ipv6Addr, String> = inv["routers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["loopback_v6"].as_str().unwrap().parse().unwrap(),
                x["name"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let mut sessions = 0;
    for x in &r {
        let lines: Vec<&str> = x.text.lines().collect();
        for l in lines.iter().filter(|l| l.contains(" remote-as ")) {
            let peer = l.split_whitespace().nth(1).unwrap();
            assert!(
                loopbacks.contains_key(&peer.parse().unwrap()),
                "{}: {l}",
                x.router
            );
            for want in [
                format!(" neighbor {peer} ebgp-multihop 2"),
                format!(" neighbor {peer} update-source lo"),
                format!("  neighbor {peer} activate"),
            ] {
                assert!(lines.contains(&want.as_str()), "{}: {want}", x.router);
            }
            sessions += 1;
        }
        assert!(x.text.contains("router isis"), "{}: underlay", x.router);
    }
    assert_eq!(sessions, 2 * 1024);
    let leaf = &r.iter().find(|x| x.router == "le0216").unwrap().text;
    assert!(leaf.contains("ipv6 route 3fff:3:216::/48 blackhole\n"));
    assert!(leaf.contains("  network 3fff:3:216::/48\n"));
    let spine = &r.iter().find(|x| x.router == "sp0133").unwrap().text;
    assert!(
        !spine.contains("\n  network 3fff"),
        "only leaves originate IPv6"
    );
}

/// The BGP sets advertise IPv4 loopbacks over their IPv6 sessions (RFC
/// 8950) unless `ipv4_loopbacks` is turned off; IS-IS never carries IPv4.
#[test]
fn ipv4_loopbacks_in_bgp_only() {
    let (_tmp, lab) = new_lab("baseline", 2);
    let off = [(
        "ipv4_loopbacks".to_string(),
        serde_norway::Value::Bool(false),
    )];
    for set in [
        "ebgp-0-unique-as",
        "ebgp-1-pod-spine-as",
        "ebgp-2-plane-as",
        "ebgp-3-leaf-filter",
        "ebgp-overlay-spines",
    ] {
        let on = render(&lab, set);
        for x in &on {
            let t = &x.text;
            let id = t
                .lines()
                .find_map(|l| l.strip_prefix(" bgp router-id "))
                .unwrap();
            assert!(
                t.contains(&format!("  network {id}/32\n")),
                "{set} {}",
                x.router
            );
            assert_eq!(
                t.matches(" capability extended-nexthop\n").count(),
                t.matches(" remote-as ").count(),
                "{set} {}",
                x.router
            );
            assert!(t.contains(" address-family ipv4 unicast\n"));
        }
        let sets = [RoutingSet::open(&lab, set).unwrap()];
        for x in routing::render(&lab, &sets, &off).unwrap() {
            assert!(!x.text.contains("ipv4 unicast"), "{set} {}", x.router);
            assert!(!x.text.contains("extended-nexthop"), "{set} {}", x.router);
        }
    }
    for x in render(&lab, "isis") {
        let isis = x.text.split("router isis").nth(1).unwrap();
        assert!(!isis.contains("ip router isis") && !x.text.contains(" ip router isis"));
    }
}
