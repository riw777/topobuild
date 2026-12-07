//! Checks build/routers.json: valid JSON, every router once, the same
//! fields its template sees, and links that agree from both ends.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use butterflybuild::sizing::Sizing;
use butterflybuild::topology::Topology;
use serde_json::Value;
use tempfile::TempDir;
use topocore::inventory::{FORMAT, INVENTORY_FILE};
use topocore::lab::Lab;
use topocore::settings::Settings;

fn build(settings: Settings) -> (TempDir, PathBuf, Value, Topology) {
    let (tmp, root) = common::baseline_lab("inv", &settings);
    let lab = Lab::open(&root).unwrap();
    let topo = Topology::with_prefix(
        Sizing::from_pods(butterflybuild::butterfly::pods(&settings).unwrap()).unwrap(),
        settings.ipv6_prefix,
    );
    lab.build(&butterflybuild::butterfly::fabric(&topo), &lab.settings)
        .unwrap();
    let build = root.join("build");
    let text = fs::read_to_string(build.join(INVENTORY_FILE)).unwrap();
    let doc: Value = serde_json::from_str(&text).expect("routers.json is valid JSON");
    (tmp, build, doc, topo)
}

fn routers(doc: &Value) -> BTreeMap<String, &Value> {
    doc["routers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["name"].as_str().unwrap().to_string(), r))
        .collect()
}

#[test]
fn header_and_routers() {
    let (_tmp, build, doc, topo) = build(Settings {
        ..butterflybuild::butterfly::settings(3)
    });
    assert_eq!(doc["format"], FORMAT);
    assert_eq!(doc["lab"], "inv");
    assert_eq!(doc["topology"], "butterfly");
    assert_eq!(doc["pods"], 3);
    assert_eq!(doc["planes"], topo.sizing.planes);
    assert_eq!(doc["spines_per_plane"], topo.sizing.spines_per_plane());
    assert_eq!(doc["ipv6_prefix"], "3fff::/24");
    assert_eq!(doc["management"], true);

    let rs = routers(&doc);
    assert_eq!(rs.len(), topo.nodes.len(), "every router exactly once");
    for (name, r) in &rs {
        assert_eq!(r["container"], format!("clab-inv-{name}"));
        let config = r["config"].as_str().unwrap();
        assert!(build.join(config).is_file(), "{name}: {config} exists");
        // The base config holds the loopbacks listed for this router.
        let text = fs::read_to_string(build.join(config)).unwrap();
        for lo in ["loopback_v4", "loopback_v6"] {
            let addr = r[lo].as_str().unwrap();
            assert!(text.contains(addr), "{name}: {lo} {addr} in frr.conf");
        }
    }
    // Leaf and spine routers have a pod; plane routers have a plane.
    assert_eq!(rs["le0302"]["pod"], 3);
    assert!(rs["le0302"].get("plane").is_none());
    assert_eq!(rs["fa0201"]["plane"], 2);
    assert!(rs["fa0201"].get("pod").is_none());
}

/// Each interface's peer has the matching interface pointing back, with
/// the two addresses swapped and the same peer fields as the router itself.
#[test]
fn links_agree_from_both_ends() {
    let (_tmp, _, doc, topo) = build(Settings {
        ..butterflybuild::butterfly::settings(5)
    });
    let rs = routers(&doc);
    let mut ends = 0;
    for (name, r) in &rs {
        for i in r["interfaces"].as_array().unwrap() {
            ends += 1;
            let peer = i["peer"]["name"].as_str().unwrap();
            let p = rs[peer];
            let back = p["interfaces"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["name"] == i["peer_interface"])
                .unwrap_or_else(|| panic!("{peer} has no {}", i["peer_interface"]));
            assert_eq!(back["peer"]["name"], name.as_str());
            assert_eq!(back["peer_interface"], i["name"]);
            assert_eq!(back["ipv6"], i["peer_ipv6"]);
            assert_eq!(back["peer_ipv6"], i["ipv6"]);
            for f in [
                "role",
                "device_id",
                "group",
                "number",
                "loopback_v4",
                "loopback_v6",
            ] {
                assert_eq!(i["peer"][f], p[f], "{name} -> {peer}: {f}");
            }
        }
    }
    assert_eq!(ends, 2 * topo.links.len(), "every link seen from both ends");
}

#[test]
fn follows_settings() {
    let (_tmp, _, doc, _) = build(Settings {
        ipv6_prefix: "3fff:100::/24".parse().unwrap(),
        management: false,
        ..butterflybuild::butterfly::settings(2)
    });
    assert_eq!(doc["ipv6_prefix"], "3fff:100::/24");
    assert_eq!(doc["management"], false);
    let rs = routers(&doc);
    assert!(
        rs["sp0133"]["loopback_v6"]
            .as_str()
            .unwrap()
            .starts_with("3fff:110:")
    );
}
