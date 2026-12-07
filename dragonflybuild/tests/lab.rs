//! `dragonflybuild new` and `build`, and the starter's IS-IS set
//! rendered on top.

use std::fs;
use std::path::Path;

use dragonflybuild::sizing::DragonflySettings;
use tempfile::TempDir;
use topocore::lab::Lab;
use topocore::routing::{self, RoutingSet};
use topocore::settings::SETTINGS_FILE;

fn config(root: &Path, router: &str) -> String {
    fs::read_to_string(root.join("build/configs").join(router).join("frr.conf")).unwrap()
}

/// A new lab with `own` as its size, built.
fn built(tmp: &TempDir, own: &DragonflySettings) -> (std::path::PathBuf, Lab) {
    let root = tmp.path().join("df");
    dragonflybuild::create(&root, "baseline").unwrap();
    let mut lab = Lab::open(&root).unwrap();
    lab.settings = dragonflybuild::settings(own);
    let topo = dragonflybuild::topology::topology(
        &dragonflybuild::size(&lab.settings).unwrap(),
        lab.settings.ipv6_prefix,
    );
    let summary = lab.build(&topo, &lab.settings).unwrap();
    assert_eq!(summary.configs, topo.routers.len());
    (root, lab)
}

fn render(lab: &Lab, set: &str, vars: &[&str]) -> Vec<routing::Rendered> {
    let set = RoutingSet::open(lab, set).unwrap();
    let overrides: Vec<_> = vars
        .iter()
        .map(|v| routing::parse_override(v).unwrap())
        .collect();
    routing::render(lab, &[set], &overrides).unwrap()
}

fn text<'a>(r: &'a [routing::Rendered], name: &str) -> &'a str {
    &r.iter()
        .find(|x| x.router == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .text
}

#[test]
fn new_lab_has_defaults() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("df");
    let lab = dragonflybuild::create(&root, "baseline").unwrap();
    let yaml = fs::read_to_string(root.join(SETTINGS_FILE)).unwrap();
    assert!(
        yaml.contains("topology: dragonfly")
            && yaml.contains("routers_per_group: 4")
            && yaml.contains("# groups: 9"),
        "{yaml}"
    );
    assert_eq!(
        lab.settings,
        dragonflybuild::settings(&DragonflySettings::default())
    );
    assert_eq!(
        dragonflybuild::size(&lab.settings).unwrap().total_routers(),
        36
    );
    for f in dragonflybuild::starters::TEMPLATE_FILES {
        assert!(root.join("templates").join(f).exists(), "{f}");
    }
    assert!(dragonflybuild::create(&root, "baseline").is_err());
}

#[test]
fn bad_settings_are_reported() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("df");
    dragonflybuild::create(&root, "baseline").unwrap();
    let file = root.join(SETTINGS_FILE);
    let yaml = fs::read_to_string(&file).unwrap();
    fs::write(&file, yaml.replace("# groups: 9", "groups: 12")).unwrap();
    let e = format!(
        "{:#}",
        dragonflybuild::size(&Lab::open(&root).unwrap().settings).unwrap_err()
    );
    assert!(e.contains("2-9") && e.contains("lab.yaml"), "{e}");
    fs::write(&file, yaml.replace("# groups: 9", "planes: 2")).unwrap();
    let e = format!(
        "{:#}",
        dragonflybuild::size(&Lab::open(&root).unwrap().settings).unwrap_err()
    );
    assert!(e.contains("planes"), "{e}");
}

#[test]
fn default_lab_builds_and_renders_isis() {
    let tmp = TempDir::new().unwrap();
    let (root, lab) = built(&tmp, &DragonflySettings::default());
    assert_eq!(
        fs::read_dir(root.join("build/configs")).unwrap().count(),
        36
    );

    let dr = config(&root, "dr0101");
    assert!(
        dr.starts_with("frr defaults datacenter\nhostname dr0101\n! router 1 of group 1\n"),
        "{dr}"
    );
    assert!(dr.contains("! local links: the rest of group 1\n"), "{dr}");
    assert!(
        dr.contains("interface eth03\n description to dr0104\n ipv6 address 3fff:1:01:0104::1/64"),
        "{dr}"
    );
    assert!(
        dr.contains(
            "! global links: other groups\n!\ninterface eth04\n description to dr0204 (group 2)\n ipv6 address 3fff:2:0102::0101/64"
        ),
        "{dr}"
    );
    assert!(
        dr.contains(" ip address 10.10.1.1/32\n ipv6 address 3fff:10:10:0101::0101/128"),
        "{dr}"
    );
    let plan = fs::read_to_string(root.join("build/plan.json")).unwrap();
    assert!(plan.contains("group 9 uplinks"), "{plan}");

    let r = render(&lab, "isis", &[]);
    assert_eq!(r.len(), 36);
    let dr = text(&r, "dr0103");
    assert!(dr.contains(" net 49.0001.0010.0010.0103.00\n"), "{dr}");
    assert!(
        dr.contains("interface eth05\n ipv6 router isis labnet"),
        "{dr}"
    );
    let mut nets: Vec<&str> = r
        .iter()
        .map(|x| x.text.lines().find(|l| l.starts_with(" net ")).unwrap())
        .collect();
    nets.sort();
    nets.dedup();
    assert_eq!(nets.len(), 36);
}

#[test]
fn fewer_groups_leave_ports_unused() {
    let tmp = TempDir::new().unwrap();
    let own = DragonflySettings {
        routers_per_group: 4,
        global_per_router: 2,
        groups: Some(4),
    };
    let (root, _) = built(&tmp, &own);
    // 3 global ports per group in use: dr01 router 1 both, router 2 one.
    assert!(config(&root, "dr0102").contains("interface eth04\n"));
    assert!(!config(&root, "dr0102").contains("interface eth05\n"));
    assert!(!config(&root, "dr0103").contains("interface eth04\n"));
}
