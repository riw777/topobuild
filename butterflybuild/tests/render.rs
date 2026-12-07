//! Builds the baseline lab (starters/baseline) and compares the output with
//! the original templates in tests/fixtures/. Also checks how bad labs fail.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use butterflybuild::sizing::Sizing;
use butterflybuild::topology::Topology;
use tempfile::TempDir;
use topocore::lab::Lab;
use topocore::settings::Settings;

const PODS: u32 = 8; // 4 planes, as in the fixtures

/// Copy the baseline lab's templates into a temporary lab folder `name`,
/// so tests never write into starters/.
fn baseline_copy(name: &str) -> (TempDir, PathBuf) {
    common::baseline_lab(name, &butterflybuild::butterfly::settings(2))
}

fn topo(pods: u32) -> Topology {
    Topology::build(Sizing::from_pods(pods).unwrap())
}

fn read(root: &Path, router: &str) -> String {
    fs::read_to_string(root.join("build/configs").join(router).join("frr.conf")).unwrap()
}

/// The spine and plane fixtures start with a blank line; the generated
/// configs don't.
fn expected(fixture_text: String) -> String {
    fixture_text.trim_start_matches('\n').to_string()
}

#[test]
fn baseline_reproduces_fixtures() {
    let (_tmp, root) = baseline_copy("baseline");
    let lab = Lab::open(&root).unwrap();
    let summary = lab
        .build(
            &butterflybuild::butterfly::fabric(&topo(PODS)),
            &Settings::default(),
        )
        .unwrap();
    assert_eq!(summary.configs, 320);

    for pod in 1..=PODS {
        for n in 1..=16 {
            let name = format!("le{pod:02}{n:02}");
            assert_eq!(read(&root, &name), expected(common::leaf(pod, n)), "{name}");
        }
        for n in 33..=48 {
            let name = format!("sp{pod:02}{n:02}");
            assert_eq!(
                read(&root, &name),
                expected(common::spine(pod, n)),
                "{name}"
            );
        }
    }
    for plane in 1..=4 {
        for r in 1..=16 {
            let name = format!("fa{plane:02}{r:02}");
            // The fixture covers pods 1-4; drop pods 5-8 from the output.
            let full = read(&root, &name);
            let start = full.find("! to pod 05 spines").unwrap();
            let end = full.find("int lo").unwrap();
            let got = format!("{}{}", &full[..start], &full[end..]);
            assert_eq!(got, expected(common::plane(plane, r)), "{name}");
        }
    }

    // daemons and vtysh.conf are copied as they are
    for f in ["daemons", "vtysh.conf"] {
        assert_eq!(
            fs::read(root.join("build").join(f)).unwrap(),
            fs::read(root.join("templates").join(f)).unwrap()
        );
    }
}

/// Every size builds, and every router gets a config.
#[test]
fn baseline_builds_at_each_plane_count() {
    for pods in [2, 3, 5, 9, 32] {
        let (_tmp, root) = baseline_copy("baseline");
        let t = topo(pods);
        let summary = Lab::open(&root)
            .unwrap()
            .build(&butterflybuild::butterfly::fabric(&t), &Settings::default())
            .unwrap();
        assert_eq!(
            summary.configs as u32,
            t.sizing.total_routers(),
            "pods={pods}"
        );
        let n = fs::read_dir(root.join("build/configs")).unwrap().count();
        assert_eq!(n as u32, t.sizing.total_routers(), "pods={pods}");
    }
}

/// A smaller rebuild leaves no configs from the bigger one behind.
#[test]
fn rebuild_replaces_configs() {
    let (_tmp, root) = baseline_copy("baseline");
    let lab = Lab::open(&root).unwrap();
    lab.build(
        &butterflybuild::butterfly::fabric(&topo(8)),
        &Settings::default(),
    )
    .unwrap();
    lab.build(
        &butterflybuild::butterfly::fabric(&topo(2)),
        &Settings::default(),
    )
    .unwrap();
    let n = fs::read_dir(root.join("build/configs")).unwrap().count();
    assert_eq!(n, 80);
    assert!(!root.join("build/configs/le0801").exists());
}

/// Missing files are reported together: the files every lab has when the
/// lab is opened, a template for each router role when it is built.
#[test]
fn missing_files_are_all_reported() {
    let (_tmp, root) = baseline_copy("baseline");
    fs::remove_file(root.join("templates/spine.conf.j2")).unwrap();
    fs::remove_file(root.join("templates/plane.conf.j2")).unwrap();
    fs::remove_file(root.join("templates/daemons")).unwrap();
    fs::remove_file(root.join("templates/vtysh.conf")).unwrap();
    let err = Lab::open(&root).unwrap_err().to_string();
    assert!(
        err.contains("daemons") && err.contains("vtysh.conf"),
        "{err}"
    );

    fs::write(root.join("templates/daemons"), "").unwrap();
    fs::write(root.join("templates/vtysh.conf"), "").unwrap();
    let lab = Lab::open(&root).unwrap();
    let err = lab
        .build(
            &butterflybuild::butterfly::fabric(&topo(2)),
            &Settings::default(),
        )
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("spine.conf.j2") && err.contains("plane.conf.j2"),
        "{err}"
    );
    assert!(!err.contains("leaf.conf.j2"), "{err}");
}

#[test]
fn bad_lab_name_is_refused() {
    let (_tmp, root) = baseline_copy("my.lab");
    let err = Lab::open(&root).unwrap_err().to_string();
    assert!(err.contains("my.lab"), "{err}");
}

/// A typo in a template stops the build, names the template and router,
/// and leaves the previous build in place.
#[test]
fn undefined_variable_fails_and_keeps_old_build() {
    let (_tmp, root) = baseline_copy("baseline");
    let lab = Lab::open(&root).unwrap();
    lab.build(
        &butterflybuild::butterfly::fabric(&topo(2)),
        &Settings::default(),
    )
    .unwrap();
    let before = read(&root, "sp0133");

    let path = root.join("templates/spine.conf.j2");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("{{ name }}", "{{ nmae }}");
    fs::write(&path, text).unwrap();

    let err = format!(
        "{:#}",
        lab.build(
            &butterflybuild::butterfly::fabric(&topo(2)),
            &Settings::default()
        )
        .unwrap_err()
    );
    assert!(
        err.contains("spine.conf.j2") && err.contains("sp0133"),
        "{err}"
    );
    assert!(err.contains("undefined"), "{err}");
    assert_eq!(read(&root, "sp0133"), before);
}

#[test]
fn template_syntax_error_is_reported() {
    let (_tmp, root) = baseline_copy("baseline");
    fs::write(
        root.join("templates/leaf.conf.j2"),
        "{% for i in interfaces %}\n",
    )
    .unwrap();
    let err = format!(
        "{:#}",
        Lab::open(&root)
            .unwrap()
            .build(
                &butterflybuild::butterfly::fabric(&topo(2)),
                &Settings::default()
            )
            .unwrap_err()
    );
    assert!(err.contains("leaf.conf.j2"), "{err}");
}

#[test]
fn missing_or_bad_lab_yaml_is_reported() {
    let (_tmp, root) = baseline_copy("baseline");
    let file = root.join(topocore::settings::SETTINGS_FILE);

    fs::write(
        &file,
        butterflybuild::butterfly::new_settings().replace("3fff::/24", "3fff::/32"),
    )
    .unwrap();
    let err = format!("{:#}", Lab::open(&root).unwrap_err());
    assert!(err.contains("lab.yaml") && err.contains("/24"), "{err}");

    fs::remove_file(&file).unwrap();
    let err = format!("{:#}", Lab::open(&root).unwrap_err());
    assert!(err.contains("lab.yaml"), "{err}");
}
