//! `butterflybuild new`: creating a lab folder from a built-in starter.

use std::fs;

use butterflybuild::sizing::Sizing;
use butterflybuild::starters;
use butterflybuild::starters::TEMPLATE_FILES as REQUIRED_FILES;
use butterflybuild::topology::Topology;
use tempfile::TempDir;
use topocore::settings::SETTINGS_FILE;

#[test]
fn new_lab_has_starter_files_and_builds() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("labs/bad-as"); // parent created too
    let lab = butterflybuild::create(&path, "baseline").unwrap();
    assert_eq!(lab.name, "bad-as");

    let starter = starters::find("baseline").unwrap();
    for (file, text) in starter.files {
        assert_eq!(
            fs::read_to_string(path.join("templates").join(file)).unwrap(),
            *text
        );
    }
    assert_eq!(
        fs::read_dir(path.join("templates")).unwrap().count(),
        REQUIRED_FILES.len()
    );
    assert!(!path.join("build").exists());

    // lab.yaml holds the defaults, with comments
    let yaml = fs::read_to_string(path.join(SETTINGS_FILE)).unwrap();
    assert!(yaml.contains("# Number of pods"));
    assert_eq!(lab.settings, butterflybuild::butterfly::settings(2));

    let topo = Topology::build(
        Sizing::from_pods(butterflybuild::butterfly::pods(&lab.settings).unwrap()).unwrap(),
    );
    assert_eq!(
        lab.build(&butterflybuild::butterfly::fabric(&topo), &lab.settings)
            .unwrap()
            .configs,
        80
    );
}

/// The built-in starter is the same as the repo's starters/ folder.
#[test]
fn built_in_starter_matches_repo_files() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("starters/baseline/templates");
    for (file, text) in starters::find("baseline").unwrap().files {
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), *text, "{file}");
    }
}

#[test]
fn refuses_existing_folder() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("lab1");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("notes.txt"), "keep me").unwrap();
    let err = butterflybuild::create(&path, "baseline")
        .unwrap_err()
        .to_string();
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(
        fs::read_to_string(path.join("notes.txt")).unwrap(),
        "keep me"
    );
    assert!(!path.join("templates").exists());
}

#[test]
fn refuses_bad_name_before_creating_anything() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("my lab");
    assert!(butterflybuild::create(&path, "baseline").is_err());
    assert!(!path.exists());
}

#[test]
fn unknown_starter_lists_available() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("lab1");
    let err = butterflybuild::create(&path, "nope")
        .unwrap_err()
        .to_string();
    assert!(err.contains("nope") && err.contains("baseline"), "{err}");
    assert!(!path.exists());
}
