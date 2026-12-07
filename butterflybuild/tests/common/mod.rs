//! Shared test helpers: the original templates in tests/fixtures/ with
//! their placeholders filled in (see tests/fixtures/README.md).
//! The fixtures describe a 4-plane build (s = 4 spines per pod per plane).

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::fs;

pub fn fixture(name: &str) -> String {
    fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// IPv4 octets are filled unpadded, before the padded placeholders.
fn fill_ipv4(text: &str, group: u32, number: u32) -> String {
    text.replace("10.10.tt.qq", &format!("10.10.{group}.{number}"))
        .replace("10.11.tt.qq", &format!("10.11.{group}.{number}"))
}

pub fn leaf(pod: u32, n: u32) -> String {
    fill_ipv4(&fixture("leaf-template.conf"), pod, n)
        .replace("tt", &format!("{pod:02}"))
        .replace("qq", &format!("{n:02}"))
}

pub fn spine(pod: u32, n: u32) -> String {
    let plane = (n - 33) / 4 + 1;
    // "fapp" contains "pp"; fill pp before tt so "lett"/"sptt" survive.
    fill_ipv4(&fixture("spine-template.conf"), pod, n)
        .replace("pp", &format!("{plane:02}"))
        .replace("tt", &format!("{pod:02}"))
        .replace("qq", &format!("{n:02}"))
}

/// Plane router config; covers pods 1-4 only (eth01-16).
pub fn plane(plane: u32, r: u32) -> String {
    let mut text = fill_ipv4(&fixture("plane-template.conf"), plane, r);
    for j in 1..=4 {
        let spine = 33 + 4 * (plane - 1) + (j - 1);
        text = text.replace(&format!("s{j}"), &format!("{spine:02}"));
    }
    text.replace("tt", &format!("{plane:02}"))
        .replace("qq", &format!("{r:02}"))
}

/// Links as unordered pairs of "name:port" strings.
pub type LinkSet = BTreeSet<(String, String)>;

pub fn pair(a: String, b: String) -> (String, String) {
    if a <= b { (a, b) } else { (b, a) }
}

/// pod-template.yaml links for `pod`: tt = pod, bj = (pod - 1) * 4 + j.
pub fn fixture_pod_links(yaml: &str, pod: u32) -> LinkSet {
    let mut text = yaml.replace("tt", &format!("{pod:02}"));
    for j in 1..=4 {
        text = text.replace(&format!("b{j}"), &format!("{:02}", (pod - 1) * 4 + j));
    }
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("- endpoints: "))
        .map(|e| {
            let ends: Vec<String> = e
                .trim_matches(|c| c == '[' || c == ']')
                .split(',')
                .map(|s| s.trim().trim_matches('"').to_string())
                .collect();
            assert_eq!(ends.len(), 2, "bad endpoints line: {e}");
            pair(ends[0].clone(), ends[1].clone())
        })
        .collect()
}

/// A temporary lab folder `name` with the baseline starter's templates (read
/// from the repo's starters/ folder) and a lab.yaml holding `settings`.
pub fn baseline_lab(
    name: &str,
    settings: &topocore::settings::Settings,
) -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().join(name);
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("starters/baseline/templates");
    fs::create_dir_all(root.join("templates")).unwrap();
    for f in butterflybuild::starters::TEMPLATE_FILES {
        fs::copy(src.join(f), root.join("templates").join(f)).unwrap();
    }
    fs::write(
        root.join(topocore::settings::SETTINGS_FILE),
        settings.to_yaml(
            butterflybuild::butterfly::SETTINGS_HEADER,
            &butterflybuild::butterfly::settings_block(
                &butterflybuild::butterfly::ButterflySettings {
                    pods: butterflybuild::butterfly::pods(settings).unwrap(),
                },
            ),
        ),
    )
    .unwrap();
    (tmp, root)
}
