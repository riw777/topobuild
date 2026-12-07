//! Checks build/topology.clab.yaml: valid YAML, every router and link from
//! the model, bind paths that exist, and wiring that matches the original
//! pod-template.yaml.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use butterflybuild::sizing::Sizing;
use butterflybuild::topology::{Role, Topology, port_name};
use serde_norway::Value;
use tempfile::TempDir;
use topocore::clab::TOPOLOGY_FILE;
use topocore::lab::Lab;
use topocore::settings::Settings;

use common::{LinkSet, fixture, fixture_pod_links, pair};

const IMAGE: &str = "example/frr:1.0";

/// Build a copy of the baseline lab; return (tempdir, build dir, topology).
fn build(pods: u32) -> (TempDir, PathBuf, Topology) {
    build_with(Settings {
        image: IMAGE.into(),
        ..butterflybuild::butterfly::settings(pods)
    })
}

/// Build a copy of the baseline lab from its lab.yaml settings, as
/// `butterflybuild build` does.
fn build_with(settings: Settings) -> (TempDir, PathBuf, Topology) {
    let (tmp, root) = common::baseline_lab("baseline", &settings);
    let lab = Lab::open(&root).unwrap();
    assert_eq!(lab.settings, settings);
    let topo = Topology::with_prefix(
        Sizing::from_pods(butterflybuild::butterfly::pods(&settings).unwrap()).unwrap(),
        settings.ipv6_prefix,
    );
    lab.build(&butterflybuild::butterfly::fabric(&topo), &lab.settings)
        .unwrap();
    (tmp, root.join("build"), topo)
}

fn load(build_dir: &Path) -> Value {
    let text = fs::read_to_string(build_dir.join(TOPOLOGY_FILE)).unwrap();
    serde_norway::from_str(&text).expect("topology is valid YAML")
}

fn yaml_links(doc: &Value) -> Vec<(String, String)> {
    doc["topology"]["links"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|l| {
            let e = l["endpoints"].as_sequence().unwrap();
            assert_eq!(e.len(), 2);
            (
                e[0].as_str().unwrap().to_string(),
                e[1].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn header_groups_and_mgmt() {
    let (_tmp, dir, _) = build(2);
    let doc = load(&dir);
    assert_eq!(doc["name"].as_str(), Some("baseline"));
    assert_eq!(doc["mgmt"]["network"].as_str(), Some("baseline-mgmt"));
    assert_eq!(doc["mgmt"]["ipv4-subnet"].as_str(), Some("10.99.0.0/16"));
    assert_eq!(doc["mgmt"]["ipv6-subnet"].as_str(), Some("3fff:99:99::/48"));
    for g in ["leaf", "spine", "plane"] {
        let group = &doc["topology"]["groups"][g];
        assert_eq!(group["kind"].as_str(), Some("linux"), "{g}");
        assert_eq!(group["image"].as_str(), Some(IMAGE), "{g}");
    }
}

/// `management: false` puts every group in network-mode none; the default
/// leaves network-mode out (containerlab's management network).
#[test]
fn management_off() {
    let (_tmp, dir, _) = build(2);
    let doc = load(&dir);
    for g in ["leaf", "spine", "plane"] {
        assert!(
            doc["topology"]["groups"][g].get("network-mode").is_none(),
            "{g}"
        );
    }
    let (_tmp, dir, _) = build_with(Settings {
        image: IMAGE.into(),
        management: false,
        ..butterflybuild::butterfly::settings(2)
    });
    let doc = load(&dir);
    for g in ["leaf", "spine", "plane"] {
        assert_eq!(
            doc["topology"]["groups"][g]["network-mode"].as_str(),
            Some("none"),
            "{g}"
        );
    }
}

/// Every router appears once, in the right group. Groups bind daemons and
/// vtysh.conf; each node binds its own frr.conf. All bind sources exist
/// (paths are relative to build/).
#[test]
fn nodes_and_binds() {
    let (_tmp, dir, topo) = build(5);
    let doc = load(&dir);
    let nodes = doc["topology"]["nodes"].as_mapping().unwrap();
    assert_eq!(nodes.len(), topo.nodes.len());

    for n in &topo.nodes {
        let name = n.id.name();
        let y = &nodes[name.as_str()];
        let group = match n.id.role {
            Role::Leaf => "leaf",
            Role::Spine => "spine",
            Role::Plane => "plane",
            Role::Workload => unreachable!("topo.nodes holds routers only"),
        };
        assert_eq!(y["group"].as_str(), Some(group), "{name}");
        // Labels for tools that read containerlab's topology-data.json.
        assert_eq!(y["labels"]["role"].as_str(), Some(group), "{name}");
        let (key, value) = match n.id.role {
            Role::Plane => ("plane", n.id.group),
            _ => ("pod", n.id.group),
        };
        assert_eq!(
            y["labels"][key].as_str(),
            Some(value.to_string().as_str()),
            "{name}"
        );

        // containerlab merges group and node binds (checked with
        // containerlab 0.83): the node adds its own frr.conf and log
        // folder. frr.conf is read-only, so `write memory` and
        // frr-reload.py can't replace the base config in build/.
        let binds = bind_map(y);
        let frr = format!("configs/{name}/frr.conf");
        let logs = format!("../logs/frr/{name}");
        assert_eq!(
            binds,
            BTreeMap::from([
                ("/etc/frr/frr.conf:ro", frr.as_str()),
                ("/var/log/frr", logs.as_str()),
            ]),
            "{name}"
        );
        assert!(dir.join(&frr).is_file(), "{name}: {frr} missing");
        // build creates the log file, so FRR appends to one the lab's owner
        // can read.
        assert!(
            dir.join(&logs).join("frr.log").is_file(),
            "{name}: log missing"
        );
    }

    for g in ["leaf", "spine", "plane"] {
        let binds = bind_map(&doc["topology"]["groups"][g]);
        assert_eq!(
            binds,
            BTreeMap::from([
                ("/etc/frr/daemons", "daemons"),
                ("/etc/frr/vtysh.conf", "vtysh.conf")
            ]),
            "group {g}"
        );
        for src in binds.values() {
            assert!(dir.join(src).is_file(), "group {g}: {src} missing");
        }
    }
}

/// binds as {container path (with `:ro` if read-only): source path}.
fn bind_map(y: &Value) -> BTreeMap<&str, &str> {
    y["binds"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|b| b.as_str().unwrap().split_once(':').unwrap())
        .map(|(src, dst)| (dst, src))
        .collect()
}

/// Links in the YAML are exactly the model's links, and no interface is
/// used twice (or clashes with eth0, containerlab's management interface).
#[test]
fn links_match_model_at_every_plane_count() {
    for pods in [2, 3, 5, 9, 17, 32] {
        let (_tmp, dir, topo) = build(pods);
        let links = yaml_links(&load(&dir));

        let want: LinkSet = topo
            .links
            .iter()
            .map(|l| {
                pair(
                    format!("{}:{}", l.a.node.name(), port_name(l.a.port)),
                    format!("{}:{}", l.b.node.name(), port_name(l.b.port)),
                )
            })
            .collect();
        let got: LinkSet = links.iter().cloned().map(|(a, b)| pair(a, b)).collect();
        assert_eq!(got.len(), links.len(), "duplicate links, pods={pods}");
        assert_eq!(got, want, "pods={pods}");

        let mut used = BTreeSet::new();
        for (a, b) in &links {
            for e in [a, b] {
                assert!(used.insert(e.clone()), "{e} used twice, pods={pods}");
                let iface = e.split_once(':').unwrap().1;
                assert_ne!(iface, "eth0");
                assert!(iface.len() <= 15, "{e}: Linux interface names are max 15");
            }
        }
    }
}

/// The original hand-written pod-template.yaml (4 planes) agrees with the
/// generated YAML for every pod of an 8-pod build.
#[test]
fn matches_original_pod_yaml() {
    let (_tmp, dir, _) = build(8);
    let links = yaml_links(&load(&dir));
    let yaml = fixture("pod-template.yaml");
    for pod in 1..=8 {
        let prefix = [format!("le{pod:02}"), format!("sp{pod:02}")];
        let got: LinkSet = links
            .iter()
            .filter(|(a, b)| {
                [a, b]
                    .iter()
                    .any(|e| prefix.iter().any(|p| e.starts_with(p.as_str())))
            })
            .cloned()
            .map(|(a, b)| pair(a, b))
            .collect();
        assert_eq!(got, fixture_pod_links(&yaml, pod), "pod {pod}");
    }
}

/// A lab with its own IPv6 block and management subnet: both reach the
/// router configs and the topology, and nothing from 3fff::/24 is left.
#[test]
fn lab_settings_reach_configs_and_topology() {
    let settings = Settings {
        image: IMAGE.into(),
        ipv6_prefix: "3fff:100::/24".parse().unwrap(),
        mgmt_ipv4: "10.98.0.0/16".parse().unwrap(),
        ..butterflybuild::butterfly::settings(2)
    };
    let (_tmp, dir, _) = build_with(settings);

    let doc = load(&dir);
    assert_eq!(doc["mgmt"]["ipv4-subnet"].as_str(), Some("10.98.0.0/16"));
    assert_eq!(
        doc["mgmt"]["ipv6-subnet"].as_str(),
        Some("3fff:199:99::/48")
    );

    let le = fs::read_to_string(dir.join("configs/le0101/frr.conf")).unwrap();
    assert!(
        le.contains("ipv6 address 3fff:101:0133:0101::0101/64"),
        "{le}"
    );
    assert!(
        le.contains("ipv6 address 3fff:110:10:0101::0101/128"),
        "{le}"
    );
    let fa = fs::read_to_string(dir.join("configs/fa0101/frr.conf")).unwrap();
    assert!(
        fa.contains("ipv6 address 3fff:102:0133:0101::0101/64"),
        "{fa}"
    );
    assert!(
        fa.contains("ipv6 address 3fff:111:11:0101::0101/128"),
        "{fa}"
    );

    for entry in fs::read_dir(dir.join("configs")).unwrap() {
        let text = fs::read_to_string(entry.unwrap().path().join("frr.conf")).unwrap();
        for line in text.lines().filter(|l| l.contains("ipv6 address")) {
            assert!(
                line.contains(" 3fff:1"),
                "address outside 3fff:100::/24: {line}"
            );
        }
    }
}
