//! labexec: run a command in many containers of a containerlab lab, in
//! parallel, and keep each one's output. Works on any containerlab lab: it
//! reads the `topology-data.json` containerlab writes on deploy. See
//! docs/labexec.md.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::docker;

/// The file containerlab writes into its lab folder (clab-<lab>/).
pub const TOPOLOGY_DATA: &str = "topology-data.json";

/// A node of the lab, as containerlab describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    /// Docker container name (clab-<lab>-<node> by default).
    pub container: String,
    pub group: String,
    pub kind: String,
    pub image: String,
    pub labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Data {
    name: String,
    nodes: BTreeMap<String, DataNode>,
}

#[derive(Deserialize)]
struct DataNode {
    #[serde(default)]
    shortname: Option<String>,
    longname: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    image: String,
    #[serde(default)]
    labels: BTreeMap<String, String>,
}

/// A lab: its name and nodes (sorted by name).
#[derive(Debug)]
pub struct Lab {
    pub name: String,
    pub file: PathBuf,
    pub nodes: Vec<Node>,
}

/// The topology-data.json for `path`: the file itself, or searched for in
/// a folder: `<path>/`, `<path>/clab-*/`, `<path>/build/clab-*/` (a
/// topobuild lab folder).
pub fn find(path: &Path) -> Result<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if !path.is_dir() {
        bail!("{}: no such file or folder", path.display());
    }
    let direct = path.join(TOPOLOGY_DATA);
    if direct.is_file() {
        return Ok(direct);
    }
    let mut found = Vec::new();
    for dir in [path.to_path_buf(), path.join("build")] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name();
            if name.to_string_lossy().starts_with("clab-") {
                let f = e.path().join(TOPOLOGY_DATA);
                if f.is_file() {
                    found.push(f);
                }
            }
        }
    }
    found.sort();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => bail!(
            "no {TOPOLOGY_DATA} in {} (or its clab-*/ or build/clab-*/ folders): \
             containerlab writes it when it deploys the lab",
            path.display()
        ),
        _ => bail!(
            "several labs in {}; give one's {TOPOLOGY_DATA}: {}",
            path.display(),
            found
                .iter()
                .map(|f| f.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Read a lab's topology-data.json.
pub fn load(file: &Path) -> Result<Lab> {
    let text = fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    parse(&text, file)
}

fn parse(text: &str, file: &Path) -> Result<Lab> {
    let data: Data = serde_json::from_str(text)
        .with_context(|| format!("{}: not a containerlab {TOPOLOGY_DATA}", file.display()))?;
    let nodes = data
        .nodes
        .into_iter()
        .map(|(key, n)| Node {
            name: n.shortname.filter(|s| !s.is_empty()).unwrap_or(key),
            container: n.longname,
            group: n.group,
            kind: n.kind,
            image: n.image,
            labels: n.labels,
        })
        .collect();
    Ok(Lab {
        name: data.name,
        file: file.to_path_buf(),
        nodes,
    })
}

/// One term of a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Match {
    All,
    Name(String),
    Group(String),
    Kind(String),
    Label(String, String),
}

/// Which nodes to run on: terms that pick nodes (any of them), and terms
/// prefixed with `!` that leave nodes out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    pick: Vec<Match>,
    drop: Vec<Match>,
}

impl Selection {
    /// Terms: `all`, a node name (`*` and `?` match anything / one
    /// character), `group:G`, `kind:K`, `label:KEY=VALUE` (the value may
    /// use wildcards too); `!` before any of them leaves those nodes out.
    /// Terms may also be given comma-separated in one argument.
    pub fn parse<S: AsRef<str>>(terms: &[S]) -> Result<Selection> {
        let mut sel = Selection::default();
        for arg in terms {
            for term in arg.as_ref().split(',').map(str::trim) {
                if term.is_empty() {
                    continue;
                }
                let (negate, term) = match term.strip_prefix('!') {
                    Some(t) => (true, t),
                    None => (false, term),
                };
                let m = if term == "all" {
                    Match::All
                } else if let Some(g) = term.strip_prefix("group:") {
                    Match::Group(g.to_string())
                } else if let Some(k) = term.strip_prefix("kind:") {
                    Match::Kind(k.to_string())
                } else if let Some(l) = term.strip_prefix("label:") {
                    let Some((k, v)) = l.split_once('=') else {
                        bail!("{term:?}: a label term is label:KEY=VALUE");
                    };
                    Match::Label(k.to_string(), v.to_string())
                } else if term.contains(':') {
                    bail!(
                        "{term:?}: unknown term (group:, kind:, label:KEY=VALUE, or a node name)"
                    );
                } else {
                    Match::Name(term.to_string())
                };
                if negate {
                    sel.drop.push(m);
                } else {
                    sel.pick.push(m);
                }
            }
        }
        if sel.pick.is_empty() && sel.drop.is_empty() {
            bail!("no nodes given: name some, or use `all`");
        }
        Ok(sel)
    }

    /// Whether `node` is selected. With only `!` terms, everything else is.
    pub fn matches(&self, node: &Node) -> bool {
        let picked = self.pick.is_empty() || self.pick.iter().any(|m| m.matches(node));
        picked && !self.drop.iter().any(|m| m.matches(node))
    }

    /// The selected nodes, in name order; an error if there are none.
    pub fn select<'a>(&self, lab: &'a Lab) -> Result<Vec<&'a Node>> {
        let picked: Vec<&Node> = lab.nodes.iter().filter(|n| self.matches(n)).collect();
        if picked.is_empty() {
            bail!(
                "no node of lab {} matches (it has {} nodes; --list all shows them)",
                lab.name,
                lab.nodes.len()
            );
        }
        Ok(picked)
    }
}

impl Match {
    fn matches(&self, n: &Node) -> bool {
        match self {
            Match::All => true,
            Match::Name(p) => glob(p, &n.name) || glob(p, &n.container),
            Match::Group(p) => glob(p, &n.group),
            Match::Kind(p) => glob(p, &n.kind),
            Match::Label(k, p) => n.labels.get(k).is_some_and(|v| glob(p, v)),
        }
    }
}

/// `*` matches any run of characters, `?` one character; nothing else is
/// special.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    // Classic two-pointer match with backtracking to the last `*`.
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// What happened on one node.
#[derive(Debug)]
pub struct Outcome {
    pub node: String,
    pub container: String,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// None: timed out, or docker couldn't run (see `error`).
    pub code: Option<i32>,
    pub timed_out: bool,
    /// Docker itself couldn't be started.
    pub error: Option<String>,
    pub seconds: f64,
}

impl Outcome {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// One word or so for the summary.
    pub fn status(&self) -> String {
        if let Some(e) = &self.error {
            format!("error: {e}")
        } else if self.timed_out {
            "timed out".to_string()
        } else {
            // The first line of stderr says why (docker's own errors too,
            // e.g. a container that isn't running).
            let why = String::from_utf8_lossy(&self.stderr)
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| {
                    let short: String = l.chars().take(120).collect();
                    format!(": {short}")
                })
                .unwrap_or_default();
            match self.code {
                Some(0) => "ok".to_string(),
                Some(c) => format!("exit {c}{why}"),
                None => format!("killed{why}"),
            }
        }
    }
}

/// Run `args` in each node's container, `parallel` at a time.
pub fn run(nodes: &[&Node], args: &[String], parallel: usize, timeout: Duration) -> Vec<Outcome> {
    docker::parallel(nodes, parallel, |n| {
        let start = Instant::now();
        let r = docker::exec_args(&n.container, args, timeout);
        let seconds = start.elapsed().as_secs_f64();
        match r {
            Ok(e) => Outcome {
                node: n.name.clone(),
                container: n.container.clone(),
                stdout: e.stdout,
                stderr: e.stderr,
                code: e.code,
                timed_out: e.timed_out,
                error: None,
                seconds,
            },
            Err(err) => Outcome {
                node: n.name.clone(),
                container: n.container.clone(),
                stdout: Vec::new(),
                stderr: Vec::new(),
                code: None,
                timed_out: false,
                error: Some(format!("{err:#}")),
                seconds,
            },
        }
    })
}

/// File name for a node's output: `.json` if it is a JSON object or array
/// (e.g. a vtysh `show ... json`), else `.txt`.
pub fn output_name(node: &str, stdout: &[u8]) -> String {
    let first = stdout.iter().find(|b| !b.is_ascii_whitespace()).copied();
    let json = matches!(first, Some(b'{' | b'['))
        && serde_json::from_slice::<serde_json::Value>(stdout)
            .is_ok_and(|v| v.is_object() || v.is_array());
    format!("{node}.{}", if json { "json" } else { "txt" })
}

/// Write each node's output into `dir` (`<node>.txt` or `.json`, and
/// `<node>.err` when it wrote to stderr), and `summary.tsv`: node,
/// container, status, seconds, bytes.
pub fn save(dir: &Path, outcomes: &[Outcome], header: &str) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut summary = String::from(header);
    summary.push_str("node\tcontainer\tstatus\tseconds\tbytes\n");
    for o in outcomes {
        let file = dir.join(output_name(&o.node, &o.stdout));
        fs::write(&file, &o.stdout).with_context(|| format!("writing {}", file.display()))?;
        if !o.stderr.is_empty() {
            let file = dir.join(format!("{}.err", o.node));
            fs::write(&file, &o.stderr).with_context(|| format!("writing {}", file.display()))?;
        }
        summary.push_str(&format!(
            "{}\t{}\t{}\t{:.2}\t{}\n",
            o.node,
            o.container,
            o.status().replace('\t', " "),
            o.seconds,
            o.stdout.len()
        ));
    }
    let file = dir.join("summary.tsv");
    fs::write(&file, summary).with_context(|| format!("writing {}", file.display()))
}

/// The default output folder: labexec/<lab>/<UTC time>[-<name>] under the
/// current folder, e.g. labexec/mylab/20261206T210405Z-before; with -2,
/// -3, ... added if a run in the same second has it already.
pub fn default_dir(lab: &str, name: Option<&str>) -> PathBuf {
    let time: String = crate::applylog::utc_now()
        .chars()
        .filter(|c| !matches!(c, '-' | ':'))
        .collect();
    let leaf = match name {
        Some(n) => format!("{time}-{n}"),
        None => time,
    };
    unused(&Path::new("labexec").join(lab).join(leaf))
}

/// `dir`, or `dir-2`, `dir-3`, ... : the first that doesn't exist.
fn unused(dir: &Path) -> PathBuf {
    let mut candidate = dir.to_path_buf();
    let mut n = 1;
    while candidate.exists() {
        n += 1;
        candidate = PathBuf::from(format!("{}-{n}", dir.display()));
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = r#"{
      "name": "lx", "type": "clab",
      "nodes": {
        "le0101": {"shortname": "le0101", "longname": "clab-lx-le0101", "group": "leaf",
                   "kind": "linux", "image": "frr",
                   "labels": {"role": "leaf", "pod": "1", "containerlab": "lx"}},
        "sp0233": {"shortname": "sp0233", "longname": "clab-lx-sp0233", "group": "spine",
                   "kind": "linux", "image": "frr",
                   "labels": {"role": "spine", "pod": "2"}},
        "fa0101": {"shortname": "fa0101", "longname": "clab-lx-fa0101", "group": "plane",
                   "kind": "linux", "image": "frr",
                   "labels": {"role": "plane", "plane": "1"}},
        "srl1":   {"longname": "clab-lx-srl1", "kind": "nokia_srlinux", "image": "srl"}
      },
      "links": []
    }"#;

    fn lab() -> Lab {
        parse(DATA, Path::new("t.json")).unwrap()
    }

    fn names(terms: &[&str]) -> Vec<String> {
        let lab = lab();
        Selection::parse(terms)
            .unwrap()
            .select(&lab)
            .map(|v| v.iter().map(|n| n.name.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn reads_nodes() {
        let lab = lab();
        assert_eq!(lab.name, "lx");
        let n: Vec<&str> = lab.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(n, ["fa0101", "le0101", "sp0233", "srl1"]);
        assert_eq!(lab.nodes[3].container, "clab-lx-srl1");
        assert_eq!(lab.nodes[3].group, "");
    }

    #[test]
    fn selections() {
        assert_eq!(names(&["all"]).len(), 4);
        assert_eq!(names(&["le0101"]), ["le0101"]);
        assert_eq!(names(&["clab-lx-le0101"]), ["le0101"]);
        assert_eq!(names(&["*01"]), ["fa0101", "le0101"]);
        assert_eq!(names(&["group:spine,group:plane"]), ["fa0101", "sp0233"]);
        assert_eq!(names(&["kind:nokia_*"]), ["srl1"]);
        assert_eq!(names(&["label:pod=1"]), ["le0101"]);
        assert_eq!(names(&["label:role=*"]), ["fa0101", "le0101", "sp0233"]);
        assert_eq!(
            names(&["label:role=*", "!label:pod=2"]),
            ["fa0101", "le0101"]
        );
        // Only exclusions: everything else.
        assert_eq!(names(&["!srl1"]), ["fa0101", "le0101", "sp0233"]);
        // Nothing matches: an error (names() gives empty).
        assert!(names(&["le9999"]).is_empty());
        assert!(Selection::parse(&["pod:1"]).is_err());
        assert!(Selection::parse(&["label:pod"]).is_err());
        assert!(Selection::parse::<&str>(&[]).is_err());
    }

    #[test]
    fn globs() {
        assert!(glob("le01*", "le0101"));
        assert!(glob("*", ""));
        assert!(glob("l?0*1", "le0101"));
        assert!(glob("*0*1*", "le0101"));
        assert!(!glob("le01", "le0101"));
        assert!(!glob("le?", "le0101"));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*b*c", "aXXbYY"));
    }

    #[test]
    fn output_names() {
        assert_eq!(output_name("le0101", b"{\"a\": 1}\n"), "le0101.json");
        assert_eq!(output_name("le0101", b"[]"), "le0101.json");
        assert_eq!(output_name("le0101", b"BGP summary\n"), "le0101.txt");
        assert_eq!(output_name("le0101", b"0\n"), "le0101.txt");
        assert_eq!(output_name("le0101", b"true\n"), "le0101.txt");
        assert_eq!(output_name("le0101", b"null\n"), "le0101.txt");
        assert_eq!(output_name("le0101", b""), "le0101.txt");
        assert_eq!(output_name("le0101", b"\n"), "le0101.txt");
    }

    #[test]
    fn unused_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("t");
        assert_eq!(unused(&d), d);
        fs::create_dir(&d).unwrap();
        let d2 = tmp.path().join("t-2");
        assert_eq!(unused(&d), d2);
        fs::create_dir(&d2).unwrap();
        assert_eq!(unused(&d), tmp.path().join("t-3"));
    }

    #[test]
    fn statuses() {
        let o = |code, stderr: &str, timed_out| Outcome {
            node: "n".into(),
            container: "c".into(),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
            code,
            timed_out,
            error: None,
            seconds: 0.0,
        };
        assert_eq!(o(Some(0), "", false).status(), "ok");
        assert_eq!(o(Some(1), "", false).status(), "exit 1");
        assert_eq!(
            o(
                Some(1),
                "\nError response from daemon: container c is not running\n",
                false
            )
            .status(),
            "exit 1: Error response from daemon: container c is not running"
        );
        assert_eq!(o(None, "", true).status(), "timed out");
    }

    #[test]
    fn finds_the_data_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(find(root).is_err());
        let clab = root.join("build/clab-lx");
        fs::create_dir_all(&clab).unwrap();
        fs::write(clab.join(TOPOLOGY_DATA), DATA).unwrap();
        assert_eq!(find(root).unwrap(), clab.join(TOPOLOGY_DATA));
        assert_eq!(find(&clab).unwrap(), clab.join(TOPOLOGY_DATA));
        let other = root.join("clab-other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join(TOPOLOGY_DATA), DATA).unwrap();
        assert!(find(root).unwrap_err().to_string().contains("several labs"));
    }
}
