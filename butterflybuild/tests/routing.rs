//! The program's handling of routing sets: loading, rendering on top of
//! the base configs, knobs, stacking, and the errors a user is likely to
//! meet.
//!
//! Uses the test sets in tests/fixtures/routing/ (t-base, t-probe,
//! t-needs-ospf), not the starters, so the starter sets can change freely.
//! The starter sets have their own checks in tests/starter_sets.rs.

use std::fs;
use std::path::{Path, PathBuf};

use butterflybuild::sizing::Sizing;
use butterflybuild::starters::SET_FILES;
use butterflybuild::topology::Topology;
use tempfile::TempDir;
use topocore::lab::Lab;
use topocore::routing::{self, RoutingSet};

/// A lab with the baseline base templates and only the test routing sets,
/// built with `pods` pods.
fn built_lab(pods: u32) -> (TempDir, PathBuf, Lab) {
    let (tmp, root, lab) = unbuilt_lab();
    build(&lab, pods);
    (tmp, root, lab)
}

fn unbuilt_lab() -> (TempDir, PathBuf, Lab) {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("rt");
    butterflybuild::create(&root, "baseline").unwrap();
    let routing_dir = root.join(routing::ROUTING_DIR);
    fs::remove_dir_all(&routing_dir).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/routing");
    for set in fs::read_dir(&fixtures).unwrap() {
        let set = set.unwrap();
        let dest = routing_dir.join(set.file_name());
        fs::create_dir_all(&dest).unwrap();
        for f in fs::read_dir(set.path()).unwrap() {
            let f = f.unwrap();
            fs::copy(f.path(), dest.join(f.file_name())).unwrap();
        }
    }
    let lab = Lab::open(&root).unwrap();
    (tmp, root, lab)
}

fn build(lab: &Lab, pods: u32) {
    let topo = Topology::with_prefix(Sizing::from_pods(pods).unwrap(), lab.settings.ipv6_prefix);
    lab.build(&butterflybuild::butterfly::fabric(&topo), &lab.settings)
        .unwrap();
}

fn render(lab: &Lab, sets: &[&str], vars: &[&str]) -> anyhow::Result<Vec<routing::Rendered>> {
    let sets = sets
        .iter()
        .map(|s| RoutingSet::open(lab, s))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let overrides = vars
        .iter()
        .map(|v| routing::parse_override(v))
        .collect::<anyhow::Result<Vec<_>>>()?;
    routing::render(lab, &sets, &overrides)
}

fn config<'a>(r: &'a [routing::Rendered], name: &str) -> &'a str {
    &r.iter().find(|x| x.router == name).unwrap().text
}

fn err<T>(r: anyhow::Result<T>) -> String {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn loads_and_lists_sets() {
    let (_tmp, root, lab) = built_lab(2);
    assert_eq!(
        routing::list(&lab).unwrap(),
        ["t-base", "t-needs-ospf", "t-probe"]
    );
    for f in SET_FILES {
        assert!(root.join("routing/t-base").join(f).is_file(), "{f}");
    }
    let set = RoutingSet::open(&lab, "t-base").unwrap();
    assert_eq!(set.file.needs, ["isisd"]);
    assert_eq!(
        set.file.description,
        "test set with a template per role and two knobs"
    );
    assert_eq!(set.file.vars.len(), 2);
    assert_eq!(set.file.quiet, Some(25));
    // t-base loops over active links; t-probe never mentions them.
    assert!(set.uses_active);
    assert!(!RoutingSet::open(&lab, "t-probe").unwrap().uses_active);
    // Leaving out needs and quiet is fine: they default.
    let probe = RoutingSet::open(&lab, "t-probe").unwrap().file;
    assert!(probe.needs.is_empty());
    assert_eq!(probe.quiet, None);
}

/// Each router's config is its base config, then the set's part from the
/// template for its role.
#[test]
fn renders_on_top_of_base() {
    let (_tmp, root, lab) = built_lab(2);
    let r = render(&lab, &["t-base"], &[]).unwrap();
    assert_eq!(r.len(), 80);
    for x in &r {
        assert_eq!(x.container, format!("clab-rt-{}", x.router));
    }

    let le = config(&r, "le0101");
    let (base, part) = le.split_once("! routing set: t-base\n").unwrap();
    assert!(base.starts_with("frr defaults datacenter\nhostname le0101\n"));
    // As FRR shows it, so frr-reload.py sees no change to the base config:
    // short IPv6 addresses, `interface` in full, no top-level exit at the end.
    assert!(
        base.contains(" ipv6 address 3fff:1:133:101::101/64\n"),
        "{base}"
    );
    assert!(
        base.contains("\ninterface lo\n ip address 10.10.1.1/32\n"),
        "{base}"
    );
    assert!(!base.contains("\nint lo"));
    assert!(base.ends_with("exit\n!\n!\n"), "{base}");
    assert_eq!(
        base.matches("\nexit\n").count(),
        16 + 1,
        "one exit per interface"
    );

    assert!(
        part.starts_with("!\n! t-base leaf template\nrouter isis t\n"),
        "{part}"
    );
    assert!(part.contains(" net 49.0001.0001.0001.0101.00\n"));
    assert!(part.contains(" advertise-passive-only\n"));
    assert_eq!(part.matches(" isis metric 10\n").count(), 16);
    assert!(config(&r, "sp0133").contains("! t-base spine template\n"));
    assert!(config(&r, "fa0102").contains("! t-base plane template\n"));
    assert!(config(&r, "fa0102").contains(" net 49.0001.0001.0001.0102.00\n"));

    // Every address is in short form: no group with a leading zero.
    for x in &r {
        for word in x.text.split_whitespace() {
            let addr = word.split('/').next().unwrap();
            if addr.parse::<std::net::Ipv6Addr>().is_ok() && addr.contains(':') {
                assert!(
                    addr.split(':').all(|g| g.len() <= 1 || !g.starts_with('0')),
                    "{}: {addr}",
                    x.router
                );
            }
        }
    }

    // write puts them in build/routing/<router>.conf; base configs untouched.
    let before = fs::read_to_string(root.join("build/configs/le0101/frr.conf")).unwrap();
    let dir = routing::write(&lab, &r).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 80);
    assert_eq!(fs::read_to_string(dir.join("le0101.conf")).unwrap(), le);
    let after = fs::read_to_string(root.join("build/configs/le0101/frr.conf")).unwrap();
    assert_eq!(before, after);
}

#[test]
fn knobs_and_overrides() {
    let (_tmp, _root, lab) = built_lab(2);
    let r = render(&lab, &["t-base"], &["flag=false", "metric=25"]).unwrap();
    let le = config(&r, "le0101");
    assert!(!le.contains("advertise-passive-only"));
    assert_eq!(le.matches(" isis metric 25\n").count(), 16);
    // String values work too.
    let r = render(&lab, &["t-probe"], &["label=two words"]).unwrap();
    assert!(config(&r, "le0101").contains("; two words;"));

    let e = err(render(&lab, &["t-base"], &["metirc=5"]));
    assert!(e.contains("metirc") && e.contains("flag, metric"), "{e}");
    assert!(render(&lab, &["t-base"], &["no-equals-sign"]).is_err());
}

/// Sets stack in the order given; routing templates see the whole router
/// list, routers by name, their knobs and the lab-wide variables.
#[test]
fn stacking_and_extra_variables() {
    let (_tmp, _root, lab) = built_lab(2);
    let r = render(&lab, &["t-base", "t-probe"], &["label=changed"]).unwrap();
    let le = config(&r, "le0101");
    assert!(le.find("! routing set: t-base").unwrap() < le.find("! routing set: t-probe").unwrap());
    assert!(
        le.contains(
            "! le0101 (leaf) sees 80 routers; sp0133 lo 3fff:10:10:133::133 ; peer sp0133 ; \
             changed; pods 2; lab rt; topology butterfly\n"
        ),
        "{le}"
    );
    // A knob override reaches every set that has the knob, and only those.
    assert!(le.contains(" isis metric 10\n"));

    let r = render(&lab, &["t-probe", "t-base"], &[]).unwrap();
    let le = config(&r, "le0101");
    assert!(le.find("! routing set: t-probe").unwrap() < le.find("! routing set: t-base").unwrap());
    assert!(le.contains("; hello;"));

    let e = err(render(&lab, &["t-base", "t-base"], &[]));
    assert!(e.contains("twice"), "{e}");
}

/// Applying in stages (`routing apply --stack`): t-probe goes on top of the
/// t-base the routers already run, with nothing cleared. The final configs
/// are what both sets applied at once give, and the part that was already
/// applied stays as it was.
#[test]
fn staged_apply_keeps_the_applied_sets() {
    use topocore::applied;
    let (_tmp, _root, lab) = built_lab(2);
    // 1. Apply t-base: what routing apply records for each router.
    let first = render(&lab, &["t-base"], &[]).unwrap();
    let mut record = applied::Applied::load(&lab).unwrap();
    let entry = applied::Entry {
        sets: vec!["t-base".into()],
        vars: Vec::new(),
        partial: false,
    };
    for r in &first {
        record.set(&r.router, Some(&entry));
    }
    record.save().unwrap();
    assert_eq!(
        applied::Applied::load(&lab).unwrap().get("le0101"),
        Some(&entry)
    );
    // 2. `--stack t-probe`: the recorded stack plus the new set, recorded
    //    knobs with the new ones on top.
    let stack = applied::stacked_sets(Some(&entry), &["t-probe".into()]);
    assert_eq!(stack, ["t-base", "t-probe"]);
    let merged_vars = applied::merged_vars(&entry.vars, &[]);
    assert_eq!(merged_vars, Vec::<String>::new());
    let sets: Vec<RoutingSet> = stack.iter().map(|s| RoutingSet::open(&lab, s).unwrap()).collect();
    let staged = routing::render(&lab, &sets, &[]).unwrap();
    let le = config(&staged, "le0101");
    // Same configs as applying both at once.
    let one_shot = render(&lab, &["t-base", "t-probe"], &[]).unwrap();
    assert_eq!(le, config(&one_shot, "le0101"));
    // The already-applied config is kept as it was, with the t-probe part
    // after it (and the sets in the order they were applied).
    let le_first = config(&first, "le0101");
    assert!(le.starts_with(le_first), "{le}");
    assert!(le.find("! routing set: t-base").unwrap() < le.find("! routing set: t-probe").unwrap());
}

#[test]
fn errors_are_explained() {
    let (_tmp, root, lab) = unbuilt_lab();
    let e = err(render(&lab, &["t-base"], &[]));
    assert!(e.contains("not been built"), "{e}");
    build(&lab, 2);

    let e = err(render(&lab, &["ospf"], &[]));
    assert!(
        e.contains("ospf") && e.contains("available: t-base, t-needs-ospf, t-probe"),
        "{e}"
    );

    // A set needing a daemon the lab doesn't start.
    let e = err(render(&lab, &["t-needs-ospf"], &[]));
    assert!(e.contains("ospfd") && e.contains("daemons"), "{e}");

    // Templates missing for the built lab's roles are listed together
    // when rendering; set.yaml is needed to open the set at all.
    fs::remove_file(root.join("routing/t-base/spine.conf.j2")).unwrap();
    fs::remove_file(root.join("routing/t-base/plane.conf.j2")).unwrap();
    let e = err(render(&lab, &["t-base"], &[]));
    assert!(
        e.contains("spine.conf.j2") && e.contains("plane.conf.j2") && !e.contains("leaf.conf.j2"),
        "{e}"
    );
    fs::remove_file(root.join("routing/t-base/set.yaml")).unwrap();
    let e = err(RoutingSet::open(&lab, "t-base"));
    assert!(e.contains("set.yaml"), "{e}");

    // Unknown settings in set.yaml are caught.
    let set_yaml = root.join("routing/t-probe/set.yaml");
    let text = fs::read_to_string(&set_yaml).unwrap();
    fs::write(&set_yaml, format!("{text}\nneeeds: [bgpd]\n")).unwrap();
    let e = err(RoutingSet::open(&lab, "t-probe"));
    assert!(e.contains("neeeds"), "{e}");

    // Undefined variables in a template stop the render, naming the router.
    let t = root.join("routing/t-needs-ospf/leaf.conf.j2");
    fs::write(&t, "{{ vars.nope }}\n").unwrap();
    let daemons = root.join("build/daemons");
    let text = fs::read_to_string(&daemons)
        .unwrap()
        .replace("ospfd=no", "ospfd=yes");
    fs::write(&daemons, text).unwrap();
    let e = err(render(&lab, &["t-needs-ospf"], &[]));
    assert!(e.contains("le0101") && e.contains("leaf.conf.j2"), "{e}");
}

/// Routing configs come from the built lab, so rebuilding removes them.
#[test]
fn build_removes_stale_routing_configs() {
    let (_tmp, root, lab) = built_lab(2);
    let r = render(&lab, &["t-base"], &[]).unwrap();
    routing::write(&lab, &r).unwrap();
    assert!(root.join("build/routing/le0101.conf").is_file());
    build(&lab, 3);
    assert!(!root.join("build/routing").exists());
    // Rendering follows the new build (3 pods), not lab.yaml (2).
    assert_eq!(render(&lab, &["t-base"], &[]).unwrap().len(), 128);
}

/// Each interface has `active`; templates that skip inactive links give
/// routing only on the links chosen for a step (here: a spine's links to
/// its leaves, not its uplinks to the planes).
#[test]
fn active_links() {
    let (_tmp, _root, lab) = built_lab(2);
    let sets = [RoutingSet::open(&lab, "t-base").unwrap()];
    let r = routing::Renderer::new(&lab, &sets, &[]).unwrap();
    let sp = r
        .routers()
        .iter()
        .position(|x| x["name"] == "sp0133")
        .unwrap();
    let to_leaves = |_: &serde_json::Value, i: &serde_json::Value| i["peer"]["role"] == "leaf";
    let text = r.render(sp, &to_leaves).unwrap().text;
    let part = text.split_once("! routing set: t-base\n").unwrap().1;
    let with_isis: Vec<&str> = part
        .split("interface ")
        .skip(1)
        .filter(|b| b.contains("ipv6 router isis t"))
        .map(|b| b.lines().next().unwrap())
        .collect();
    let want: Vec<String> = (1..=16)
        .map(|p| format!("eth{p:02}"))
        .chain(["lo".to_string()])
        .collect();
    assert_eq!(with_isis, want);

    // Nothing active: no link sections at all, only the loopback.
    let none = r.render(sp, &|_, _| false).unwrap().text;
    assert!(
        !none
            .split_once("! routing set")
            .unwrap()
            .1
            .contains("interface eth")
    );
    // All active is what render() gives.
    assert_eq!(
        r.render(sp, &|_, _| true).unwrap().text,
        routing::render(&lab, &sets, &[]).unwrap()[sp].text
    );
}
