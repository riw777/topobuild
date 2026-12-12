//! `railbuild new` and `build`, and the starter's IS-IS set rendered on
//! top, for each variant.

use std::fs;
use std::path::Path;

use railbuild::sizing::RailSettings;
use tempfile::TempDir;
use topocore::lab::Lab;
use topocore::routing::{self, RoutingSet};
use topocore::settings::SETTINGS_FILE;

fn config(root: &Path, router: &str) -> String {
    fs::read_to_string(root.join("build/configs").join(router).join("frr.conf")).unwrap()
}

/// A new lab with `own` as its size, built.
fn built(tmp: &TempDir, own: &RailSettings) -> (std::path::PathBuf, Lab) {
    let root = tmp.path().join("rail");
    railbuild::create(&root, "baseline").unwrap();
    let mut lab = Lab::open(&root).unwrap();
    lab.settings = railbuild::settings(own);
    let topo = railbuild::topology::topology(
        &railbuild::size(&lab.settings).unwrap(),
        lab.settings.ipv6_prefix,
    );
    let summary = lab.build(&topo, &lab.settings).unwrap();
    assert_eq!(summary.configs, topo.routers.len());
    (root, lab)
}

fn isis(lab: &Lab, vars: &[&str]) -> Vec<routing::Rendered> {
    let set = RoutingSet::open(lab, "isis").unwrap();
    let overrides: Vec<_> = vars
        .iter()
        .map(|v| routing::parse_override(v).unwrap())
        .collect();
    routing::render(lab, &[set], &overrides).unwrap()
}

fn text<'a>(r: &'a [routing::Rendered], name: &str) -> &'a str {
    let names: Vec<&str> = r.iter().take(3).map(|x| x.router.as_str()).collect();
    &r.iter()
        .find(|x| x.router == name)
        .unwrap_or_else(|| panic!("no {name} in {names:?}..."))
        .text
}

#[test]
fn new_lab_has_defaults() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("rail");
    let lab = railbuild::create(&root, "baseline").unwrap();
    let yaml = fs::read_to_string(root.join(SETTINGS_FILE)).unwrap();
    assert!(
        yaml.contains("topology: rail") && yaml.contains("fabric_per_plane: 4"),
        "{yaml}"
    );
    assert_eq!(lab.settings, railbuild::settings(&RailSettings::default()));
    assert_eq!(railbuild::size(&lab.settings).unwrap().routers(), 88);
    for f in railbuild::starters::TEMPLATE_FILES {
        assert!(root.join("templates").join(f).exists(), "{f}");
    }
    assert!(railbuild::create(&root, "baseline").is_err());
    assert!(
        railbuild::create(&tmp.path().join("x"), "nope")
            .unwrap_err()
            .to_string()
            .contains("baseline")
    );
}

#[test]
fn bad_settings_are_reported() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("rail");
    railbuild::create(&root, "baseline").unwrap();
    let file = root.join(SETTINGS_FILE);
    let yaml = fs::read_to_string(&file).unwrap();
    fs::write(
        &file,
        yaml.replace("fabric_per_plane: 4", "fabric_per_plane: 0"),
    )
    .unwrap();
    let lab = Lab::open(&root).unwrap();
    let e = format!("{:#}", railbuild::size(&lab.settings).unwrap_err());
    assert!(e.contains("rail-only") && e.contains("lab.yaml"), "{e}");
    fs::write(&file, yaml.replace("planes: 2", "planes: 2\nspines: 3")).unwrap();
    let e = format!(
        "{:#}",
        railbuild::size(&Lab::open(&root).unwrap().settings).unwrap_err()
    );
    assert!(e.contains("spines"), "{e}");
}

#[test]
fn multi_plane_builds_and_renders() {
    let tmp = TempDir::new().unwrap();
    let (root, lab) = built(&tmp, &RailSettings::default());

    let le = config(&root, "le01031");
    assert!(
        le.starts_with("frr defaults datacenter\nhostname le01031\n"),
        "{le}"
    );
    assert!(le.contains("interface eth01\n description to sp1011 (plane 1)\n ipv6 address 3fff:1:1011:0103::0103:1/64"), "{le}");
    assert!(
        le.contains(" ip address 10.1.3.1/32\n ipv6 address 3fff:10:10:0103::1/128"),
        "{le}"
    );
    assert!(!le.contains("eth03"), "{le}");
    let sp = config(&root, "sp1023");
    assert!(
        sp.contains("! to the NICs") && sp.contains("! to the fabric"),
        "{sp}"
    );
    assert!(
        sp.contains(
            "interface eth10\n description to fa0102\n ipv6 address 3fff:2:1023:0102::1023/64"
        ),
        "{sp}"
    );
    let fa = config(&root, "fa0102");
    assert!(
        fa.contains("! to group 1 rail switches") && fa.contains("! to group 2 rail switches"),
        "{fa}"
    );

    let r = isis(&lab, &[]);
    assert_eq!(r.len(), 88);
    let le = text(&r, "le01031");
    assert!(le.contains(" net 49.0001.0010.0103.0001.00\n"), "{le}");
    assert!(
        le.contains("interface eth02\n ipv6 router isis labnet"),
        "{le}"
    );
    assert!(text(&r, "sp2024").contains(" net 49.0001.0011.0011.2024.00\n"));
    assert!(text(&r, "fa0204").contains(" net 49.0001.0012.0012.0204.00\n"));
    // NETs (system ids) are unique
    let mut nets: Vec<&str> = r
        .iter()
        .map(|x| x.text.lines().find(|l| l.starts_with(" net ")).unwrap())
        .collect();
    nets.sort();
    nets.dedup();
    assert_eq!(nets.len(), 88);
}

#[test]
fn rail_only_has_server_links() {
    let tmp = TempDir::new().unwrap();
    let own = RailSettings {
        groups: 1,
        servers_per_group: 4,
        nics_per_server: 4,
        planes: 1,
        fabric_per_plane: 0,
        server_links: None,
    };
    let (root, lab) = built(&tmp, &own);
    let le = config(&root, "le01014");
    assert!(
        le.contains("interface eth02\n description to le01011 (NIC 1 of this server)"),
        "{le}"
    );
    assert!(!config(&root, "sp1011").contains("! to the fabric"));

    let r = isis(&lab, &[]);
    assert_eq!(r.len(), 20);
    assert!(text(&r, "le01014").contains("interface eth04\n ipv6 router isis"));
    // Without them, rails can't meet: IS-IS stays off the server links.
    let r = isis(&lab, &["server_links=false"]);
    let le = text(&r, "le01014")
        .split("! routing set: isis")
        .nth(1)
        .unwrap();
    assert!(
        le.contains("interface eth01\n") && !le.contains("interface eth02\n"),
        "{le}"
    );
}

#[test]
fn rail_optimized_builds() {
    let tmp = TempDir::new().unwrap();
    let own = RailSettings {
        groups: 2,
        servers_per_group: 4,
        nics_per_server: 2,
        planes: 1,
        fabric_per_plane: 2,
        server_links: Some(false),
    };
    let (root, lab) = built(&tmp, &own);
    assert_eq!(
        fs::read_dir(root.join("build/configs")).unwrap().count(),
        16 + 4 + 2
    );
    let plan = fs::read_to_string(root.join("build/plan.json")).unwrap();
    assert!(plan.contains("group 2 uplinks"), "{plan}");
    assert_eq!(isis(&lab, &[]).len(), 22);
}
