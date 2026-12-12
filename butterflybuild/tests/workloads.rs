//! Workloads in a lab folder: workloads.yaml and the starter kinds, through
//! `build`.

use std::fs;

use butterflybuild::sizing::Sizing;
use butterflybuild::topology::Topology;
use tempfile::TempDir;
use topocore::lab::Lab;

fn lab_with(rules: &str) -> (TempDir, Lab) {
    let tmp = TempDir::new().unwrap();
    let lab = butterflybuild::create(&tmp.path().join("wl"), "baseline").unwrap();
    fs::write(lab.root.join("workloads.yaml"), rules).unwrap();
    (tmp, lab)
}

fn build(lab: &Lab) -> anyhow::Result<Topology> {
    let sizing = Sizing::from_pods(butterflybuild::butterfly::pods(&lab.settings).unwrap())?;
    let topo = Topology::build(sizing)
        .with_workloads(butterflybuild::placement::place_workloads(lab, &sizing)?);
    lab.build(&butterflybuild::butterfly::fabric(&topo), &lab.settings)?;
    Ok(topo)
}

/// The starter's workloads.yaml has no rules: a new lab has no workloads.
#[test]
fn new_lab_has_kinds_and_no_workloads() {
    let tmp = TempDir::new().unwrap();
    let lab = butterflybuild::create(&tmp.path().join("wl"), "baseline").unwrap();
    for f in [
        "linux/kind.yaml",
        "linux/setup.sh.j2",
        "frr/frr.conf.j2",
        "frr/daemons",
    ] {
        assert!(lab.kinds_dir().join(f).is_file(), "{f}");
    }
    let topo = build(&lab).unwrap();
    assert!(topo.workloads.is_empty());
    assert!(!lab.build_dir().join("workloads").exists());
    let leaf = fs::read_to_string(lab.build_dir().join("configs/le0101/frr.conf")).unwrap();
    assert!(
        !leaf.contains("eth17") && !leaf.contains("ip route"),
        "{leaf}"
    );
}

#[test]
fn builds_starter_kinds() {
    let (_tmp, lab) = lab_with("- kind: linux\n  leaves: le0101\n- kind: frr\n  leaves: le0201\n");
    let topo = build(&lab).unwrap();
    assert_eq!(topo.workloads.len(), 2);
    let out = lab.build_dir().join("workloads");

    let setup = fs::read_to_string(out.join("wk01100/setup.sh")).unwrap();
    for line in [
        "ip address add 10.12.1.0/32 dev lo",
        "ip address add 3fff:12:12:01:100::100/128 dev lo nodad",
        "ip address add 3fff:3:0101:17::1:100/64 dev eth01 nodad",
        "ip -6 route replace default via 3fff:3:0101:17::0101 dev eth01\n",
        "ip -4 route replace default via inet6 3fff:3:0101:17::0101 dev eth01 src 10.12.1.0",
    ] {
        assert!(setup.contains(line), "{line}\n{setup}");
    }

    let frr = fs::read_to_string(out.join("wk02100/frr.conf")).unwrap();
    assert!(frr.contains("hostname wk02100"));
    assert!(frr.contains(" ipv6 address 3fff:3:0201:17::1:100/64"));
    assert!(frr.contains("ip route 0.0.0.0/0 3fff:3:0201:17::0201 eth01"));
    let daemons = fs::read_to_string(out.join("wk02100/daemons")).unwrap();
    assert!(daemons.contains("bgpd=yes"));

    // The leaf addresses its workload port and routes to the workload.
    let leaf = fs::read_to_string(lab.build_dir().join("configs/le0101/frr.conf")).unwrap();
    for line in [
        "interface eth17\n description to wk01100 (linux)\n ipv6 address 3fff:3:0101:17::0101/64\n",
        "ip route 10.12.1.0/32 3fff:3:0101:17::1:100 eth17\n",
        "ipv6 route 3fff:12:12:01:100::100/128 3fff:3:0101:17::1:100 eth17\n",
    ] {
        assert!(leaf.contains(line), "{line}\n{leaf}");
    }
    assert!(
        leaf.trim_end().ends_with("exit"),
        "frr.conf still ends with exit"
    );

    // routers.json: the workloads, and the leaf's workload ports.
    let inv: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(lab.build_dir().join("routers.json")).unwrap())
            .unwrap();
    let w = &inv["workloads"][0];
    assert_eq!(w["name"], "wk01100");
    assert_eq!(w["kind"], "linux");
    assert_eq!(w["container"], "clab-wl-wk01100");
    assert_eq!(w["loopback_v4"], "10.12.1.0");
    assert_eq!(w["interfaces"][0]["peer"]["name"], "le0101");
    assert_eq!(w["files"][0][0], "workloads/wk01100/setup.sh");
    let le = &inv["routers"][0];
    assert_eq!(le["name"], "le0101");
    assert_eq!(le["workload_ports"][0]["name"], "eth17");
    assert_eq!(le["workload_ports"][0]["kind"], "linux");
    let spine = inv["routers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "sp0133")
        .unwrap();
    assert_eq!(spine["workload_ports"], serde_json::json!([]));

    // Rebuilding with fewer workloads leaves no stale files behind.
    fs::write(
        lab.root.join("workloads.yaml"),
        "- kind: linux\n  leaves: le0101\n",
    )
    .unwrap();
    build(&lab).unwrap();
    assert!(out.join("wk01100").exists());
    assert!(!out.join("wk02100").exists());
}

#[test]
fn errors_name_the_problem() {
    let (_tmp, lab) = lab_with("- kind: windows\n- kind: linux\n- kind: plan9\n  leaves: pod2\n");
    let sizing = Sizing::from_pods(2).unwrap();
    let e = format!(
        "{:#}",
        butterflybuild::placement::place_workloads(&lab, &sizing).unwrap_err()
    );
    assert!(e.contains("plan9, windows"), "{e}");

    // A kind binding a file it doesn't have.
    let (_tmp, lab) = lab_with("- kind: linux\n  leaves: le0101\n");
    fs::remove_file(lab.kinds_dir().join("linux/setup.sh.j2")).unwrap();
    let e = format!("{:#}", build(&lab).unwrap_err());
    assert!(e.contains("binds setup.sh.j2"), "{e}");

    // A template error leaves build/ as it was.
    let (_tmp, lab) = lab_with("- kind: linux\n  leaves: le0101\n");
    fs::write(lab.kinds_dir().join("linux/setup.sh.j2"), "{{ nmae }}\n").unwrap();
    let e = format!("{:#}", build(&lab).unwrap_err());
    assert!(e.contains("wk01100"), "{e}");
    assert!(!lab.build_dir().join("configs").exists());
}

/// A leaf with workloads ends its base config with static routes after the
/// last section; the routing set still goes in configuration mode (no
/// top-level `exit` left before it).
#[test]
fn routing_sets_follow_workload_statics() {
    use topocore::routing::{Renderer, RoutingSet};
    let (_tmp, lab) = lab_with("- kind: linux\n  leaves: le0101\n");
    build(&lab).unwrap();
    let sets = [RoutingSet::open(&lab, "isis").unwrap()];
    let r = Renderer::new(&lab, &sets, &[]).unwrap();
    let text = r.render(0, &|_, _| true).unwrap().text;
    assert!(text.contains("hostname le0101"));
    let (base, set) = text.split_once("! routing set: isis").unwrap();
    assert!(
        base.contains("ip route 10.12.1.0/32 3fff:3:101:17::1:100"),
        "{base}"
    );
    let last = base
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && !l.starts_with('!'));
    assert_eq!(
        last,
        Some("ipv6 route 3fff:12:12:1:100::100/128 3fff:3:101:17::1:100 eth17"),
        "{base}"
    );
    assert!(set.contains("router isis labnet"));
}

/// A rule's route set reaches the frr kind's config: plain, or a template
/// rendered per workload. A kind that ignores routes gets a warning.
#[test]
fn route_sets() {
    let (_tmp, lab) = lab_with(
        "- kind: frr\n  leaves: [le0101, le0201]\n  routes: customers\n\
         - kind: frr\n  leaves: le0102\n  routes: per-host\n\
         - kind: frr\n  leaves: le0103\n",
    );
    let sizing = Sizing::from_pods(2).unwrap();
    let e = format!(
        "{:#}",
        butterflybuild::placement::place_workloads(&lab, &sizing).unwrap_err()
    );
    assert!(
        e.contains("route set customers") && e.contains("routegen"),
        "{e}"
    );

    fs::create_dir(lab.routes_dir()).unwrap();
    let set = topocore::routegen::RouteSet {
        start: "10.100.0.0/24".parse().unwrap(),
        count: 2,
        next_hop: topocore::routegen::NextHop::Blackhole,
        tag: None,
    };
    fs::write(
        lab.routes_dir().join("customers.conf"),
        set.render().unwrap(),
    )
    .unwrap();
    fs::write(
        lab.routes_dir().join("per-host.conf.j2"),
        "ip route 10.200.{{ pod }}.0/24 blackhole\n",
    )
    .unwrap();
    let topo = build(&lab).unwrap();
    let conf = |w: &str| {
        fs::read_to_string(lab.build_dir().join("workloads").join(w).join("frr.conf")).unwrap()
    };
    // le0101's workload: wk01100; le0102: wk01101; le0103: wk01102.
    for w in ["wk01100", "wk02100"] {
        let c = conf(w);
        assert!(c.contains("! Route set customers"), "{c}");
        assert!(c.contains("ip route 10.100.0.0/24 blackhole\nip route 10.100.1.0/24 blackhole\n"));
    }
    assert!(conf("wk01101").contains("ip route 10.200.1.0/24 blackhole\n"));
    assert!(!conf("wk01102").contains("Route set"));
    let inv: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(lab.build_dir().join("routers.json")).unwrap())
            .unwrap();
    assert_eq!(inv["workloads"][0]["routes"], "customers");
    assert!(inv["workloads"][0].get("static_routes").is_none());
    assert_eq!(topo.workloads.len(), 4);

    // Both forms of one set is ambiguous.
    fs::write(lab.routes_dir().join("customers.conf.j2"), "").unwrap();
    let e = format!(
        "{:#}",
        butterflybuild::placement::place_workloads(&lab, &sizing).unwrap_err()
    );
    assert!(e.contains("keep one"), "{e}");
    fs::remove_file(lab.routes_dir().join("customers.conf.j2")).unwrap();

    // linux's templates don't use static_routes: warned, not an error.
    fs::write(
        lab.root.join("workloads.yaml"),
        "- kind: linux\n  leaves: le0101\n  routes: customers\n",
    )
    .unwrap();
    let topo = Topology::build(sizing)
        .with_workloads(butterflybuild::placement::place_workloads(&lab, &sizing).unwrap());
    let summary = lab
        .build(&butterflybuild::butterfly::fabric(&topo), &lab.settings)
        .unwrap();
    assert_eq!(summary.warnings.len(), 1);
    assert!(
        summary.warnings[0].contains("kind linux"),
        "{:?}",
        summary.warnings
    );
}

/// BGP routing sets on a leaf with workloads: advertise each workload's
/// loopbacks (and, in the eBGP-only sets, the workload block), peer with
/// workloads whose kind has `bgp: true`; leaves without workloads render
/// as before.
#[test]
fn bgp_sets_with_workloads() {
    use topocore::routing::{Renderer, RoutingSet};
    let (_tmp, lab) = lab_with("- kind: frr\n  leaves: le0101\n- kind: linux\n  leaves: le0101\n");
    build(&lab).unwrap();
    for set in [
        "ebgp-0-unique-as",
        "ebgp-1-pod-spine-as",
        "ebgp-2-plane-as",
        "ebgp-3-leaf-filter",
        "ebgp-overlay-spines",
    ] {
        let sets = [RoutingSet::open(&lab, set).unwrap()];
        let r = Renderer::new(&lab, &sets, &[]).unwrap();
        let le0101 = r.render(0, &|_, _| true).unwrap().text;
        let part = le0101.split_once("! routing set:").unwrap().1;
        // wk01100 = frr (bgp) on eth17, wk01101 = linux on eth18.
        for line in [
            "ipv6 route 3fff:3:101::/48 blackhole\n",
            " neighbor 3fff:3:101:17::1:100 remote-as 65004.1100\n",
            " neighbor 3fff:3:101:17::1:100 capability extended-nexthop\n",
            "  network 10.12.1.0/32\n",
            "  network 10.12.1.1/32\n",
            "  network 3fff:3:101::/48\n",
            "  network 3fff:12:12:1:100::100/128\n",
            "  network 3fff:12:12:1:101::101/128\n",
            "  neighbor 3fff:3:101:17::1:100 activate\n",
        ] {
            assert!(part.contains(line), "{set}: {line}\n{part}");
        }
        assert!(
            !part.contains("3fff:3:101:18::1:101 "),
            "{set}: no session with linux"
        );
        let filtered = set == "ebgp-3-leaf-filter" || set == "ebgp-overlay-spines";
        assert_eq!(
            part.contains("  neighbor 3fff:3:101:17::1:100 route-map from-workload in\n")
                && part
                    .contains("route-map local-only permit 20\n match community from-workload\n"),
            filtered,
            "{set}"
        );
        let le0102 = r.render(1, &|_, _| true).unwrap().text;
        let part = le0102.split_once("! routing set:").unwrap().1;
        // (The overlay advertises every leaf's workload block anyway.)
        let block = set != "ebgp-overlay-spines" && part.contains("3fff:3:102");
        assert!(!block && !part.contains("from-workload"), "{set}: {part}");
    }
}

/// The exabgp kind: AS numbers in plain form, the route set turned into
/// ExaBGP routes, and the leaf peering with it.
#[test]
fn exabgp_kind() {
    use topocore::routing::{Renderer, RoutingSet};
    let (_tmp, lab) = lab_with("- kind: exabgp\n  leaves: le0101\n  routes: customers\n");
    fs::create_dir(lab.routes_dir()).unwrap();
    fs::write(
        lab.routes_dir().join("customers.conf"),
        "! routegen ...\nip route 10.100.0.0/24 blackhole\nipv6 route 3fff:f00::/48 blackhole tag 5\n",
    )
    .unwrap();
    let topo = build(&lab).unwrap();
    assert_eq!(topo.workloads[0].kind, "exabgp");
    let out = lab.build_dir().join("workloads/wk01100");
    let conf = fs::read_to_string(out.join("exabgp.conf")).unwrap();
    for line in [
        "neighbor 3fff:3:0101:17::0101 {\n",
        "  local-address 3fff:3:0101:17::1:100;\n",
        "  local-as 4260103244;\n", // 65004.1100
        "  peer-as 4260037618;\n",  // 65003.1010
        "    route 10.12.1.0/32 next-hop 3fff:3:0101:17::1:100;\n",
        "    route 10.100.0.0/24 next-hop 3fff:3:0101:17::1:100;\n",
        "    route 3fff:f00::/48 next-hop 3fff:3:0101:17::1:100;\n",
    ] {
        assert!(conf.contains(line), "{line}\n{conf}");
    }
    assert!(!conf.contains("routegen"), "comment lines are not routes");
    assert!(out.join("start.sh").is_file() && out.join("setup.sh").is_file());
    assert!(!out.join("Dockerfile").exists(), "not bound");
    let sets = [RoutingSet::open(&lab, "ebgp-3-leaf-filter").unwrap()];
    let leaf = Renderer::new(&lab, &sets, &[])
        .unwrap()
        .render(0, &|_, _| true)
        .unwrap()
        .text;
    assert!(
        leaf.contains(" neighbor 3fff:3:101:17::1:100 remote-as 65004.1100\n"),
        "{leaf}"
    );
}

/// Dual-homed workloads: default routes over both leaves.
#[test]
fn pairs_use_both_leaves() {
    let (_tmp, lab) = lab_with(
        "- kind: linux\n  attach: pair\n  leaves: le0101\n\
         - kind: frr\n  attach: pair\n  leaves: le0103\n",
    );
    build(&lab).unwrap();
    let out = lab.build_dir().join("workloads");
    let setup = fs::read_to_string(out.join("wk01100/setup.sh")).unwrap();
    for line in [
        "ip address add 3fff:3:0101:17::1:100/64 dev eth01 nodad\n",
        "ip address add 3fff:3:0102:17::1:100/64 dev eth02 nodad\n",
        "ip -6 route replace default nexthop via 3fff:3:0101:17::0101 dev eth01 \
         nexthop via 3fff:3:0102:17::0102 dev eth02\n",
        "ip -4 route replace default src 10.12.1.0 nexthop via inet6 3fff:3:0101:17::0101 dev eth01 \
         nexthop via inet6 3fff:3:0102:17::0102 dev eth02\n",
        "ignore_routes_with_linkdown",
    ] {
        assert!(setup.contains(line), "{line}\n{setup}");
    }
    let frr = fs::read_to_string(out.join("wk01101/frr.conf")).unwrap();
    for line in [
        "ip route 0.0.0.0/0 3fff:3:0103:17::0103 eth01\n",
        "ip route 0.0.0.0/0 3fff:3:0104:17::0104 eth02\n",
        " neighbor 3fff:3:0103:17::0103 remote-as external\n",
        " neighbor 3fff:3:0104:17::0104 remote-as external\n",
    ] {
        assert!(frr.contains(line), "{line}\n{frr}");
    }
    // Each leaf addresses its own link and routes to the workload's loopback.
    for (leaf, addr) in [
        ("le0103", "3fff:3:0103:17::1:101"),
        ("le0104", "3fff:3:0104:17::1:101"),
    ] {
        let c = fs::read_to_string(lab.build_dir().join("configs").join(leaf).join("frr.conf"))
            .unwrap();
        assert!(
            c.contains(&format!("ip route 10.12.1.1/32 {addr} eth17\n")),
            "{leaf}\n{c}"
        );
    }
}

#[test]
fn bmp_kind_and_knob() {
    use topocore::routing::{Renderer, RoutingSet};
    let (_tmp, lab) = lab_with("- kind: bmp\n  leaves: le0101\n");
    build(&lab).unwrap();

    // Its output folder: bound writable, made by build, named in routers.json.
    let yaml = fs::read_to_string(lab.build_dir().join("topology.clab.yaml")).unwrap();
    assert!(
        yaml.contains("\"../logs/workloads/wk01100:/var/log/pmacct\""),
        "{yaml}"
    );
    assert!(lab.root.join("logs/workloads/wk01100").is_dir());
    let inv: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(lab.build_dir().join("routers.json")).unwrap())
            .unwrap();
    assert_eq!(inv["workloads"][0]["logs"], "logs/workloads/wk01100");
    let out = lab.build_dir().join("workloads/wk01100");
    assert!(out.join("pmbmpd.conf").is_file() && out.join("setup.sh").is_file());

    // bgpd loads the BMP module.
    let daemons = fs::read_to_string(lab.build_dir().join("daemons")).unwrap();
    assert!(daemons.contains("-M bmp"), "{daemons}");

    // Written as FRR shows it (routers.json keeps definitions.txt's form).
    let collector: std::net::Ipv6Addr = inv["workloads"][0]["loopback_v6"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let connect = format!(
        "  bmp connect {collector} port 1790 min-retry 1000 max-retry 30000 source-interface lo\n"
    );
    for set in [
        "ebgp-0-unique-as",
        "ebgp-1-pod-spine-as",
        "ebgp-2-plane-as",
        "ebgp-3-leaf-filter",
        "ebgp-overlay-spines",
    ] {
        let sets = [RoutingSet::open(&lab, set).unwrap()];
        // Off by default.
        let off = Renderer::new(&lab, &sets, &[])
            .unwrap()
            .render_all()
            .unwrap();
        assert!(off.iter().all(|r| !r.text.contains("bmp targets")), "{set}");

        let on = Renderer::new(
            &lab,
            &sets,
            &[("bmp".to_string(), serde_norway::Value::Bool(true))],
        )
        .unwrap()
        .render_all()
        .unwrap();
        for r in &on {
            // Every role, inside its own router bgp, before its exit.
            let expect = format!(
                " !\n bmp targets wk01100\n  bmp monitor ipv4 unicast pre-policy\n  \
                 bmp monitor ipv6 unicast pre-policy\n{connect} exit\nexit\n"
            );
            assert!(r.text.contains(&expect), "{set} {}:\n{}", r.router, r.text);
        }

        // One mode given as a string, not a list.
        let one = Renderer::new(
            &lab,
            &sets,
            &[
                ("bmp".to_string(), serde_norway::Value::Bool(true)),
                (
                    "bmp_monitor".to_string(),
                    serde_norway::Value::from("loc-rib"),
                ),
            ],
        )
        .unwrap()
        .render(0, &|_, _| true)
        .unwrap()
        .text;
        assert!(
            one.contains("  bmp monitor ipv6 unicast loc-rib\n"),
            "{set}: {one}"
        );
        assert!(!one.contains("pre-policy"), "{set}");
    }
}
