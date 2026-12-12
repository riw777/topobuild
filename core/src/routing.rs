//! Routing sets: routing configuration applied to a lab after it is up.
//!
//! A set is a folder routing/<set>/ in the lab, holding set.yaml and one
//! template per kind of router. Each template writes only the routing part
//! of a router's config; the full config a router should have is its base
//! config (build/configs/<router>/frr.conf) followed by each set's part, in
//! the order the sets are given. Sets can be stacked (an IS-IS underlay,
//! then an eBGP overlay).
//!
//! Rendering works from the built lab (build/routers.json and the base
//! configs), so it always matches what was deployed, even when `build` was
//! given --pods. See docs/lab-format.md.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use minijinja::value::{Serde, merge_maps};
use minijinja::{Environment, Value, context};
use serde::Deserialize;

use crate::inventory::{FORMAT, INVENTORY_FILE};
use crate::lab::{Lab, check_name};
use crate::render;

/// Folder of routing sets in the lab, and of rendered configs in build/.
pub const ROUTING_DIR: &str = "routing";

/// Description of a set, inside its folder.
pub const SET_FILE: &str = "set.yaml";

/// Templates in a set: `<role>.conf.j2`, one for each router role the
/// lab has (checked against the built lab when rendering).
const TEMPLATE_SUFFIX: &str = ".conf.j2";

/// set.yaml.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetFile {
    /// One line saying what the set does.
    #[serde(default)]
    pub description: String,
    /// FRR daemons the set needs running (e.g. isisd).
    #[serde(default)]
    pub needs: Vec<String>,
    /// Knobs, with their defaults; templates see them as vars.<name>.
    #[serde(default)]
    pub vars: BTreeMap<String, serde_norway::Value>,
    /// Seconds `routing apply` waits with nothing changing before it
    /// counts a step as settled; longer than the set's longest protocol
    /// timer. None: the default (settle::DEFAULT_QUIET).
    #[serde(default)]
    pub quiet: Option<u64>,
    /// Sets this one goes on top of, e.g. an overlay that needs an
    /// underlay: one of them should come before it in the list given to
    /// `routing apply`. Only a warning, so a lab can still leave it out.
    #[serde(default)]
    pub stacks_on: Vec<String>,
}

/// Sets in `sets` whose `stacks_on` isn't met: none of the sets it goes on
/// top of comes before it. One message per set.
pub fn stacking_warnings(sets: &[RoutingSet]) -> Vec<String> {
    sets.iter()
        .enumerate()
        .filter(|(i, s)| {
            !s.file.stacks_on.is_empty()
                && !sets[..*i]
                    .iter()
                    .any(|e| s.file.stacks_on.contains(&e.name))
        })
        .map(|(_, s)| {
            format!(
                "routing set {} goes on top of {}, and none of them comes before it \
                 (for example: routing apply <lab> {} {})",
                s.name,
                s.file.stacks_on.join(" or "),
                s.file.stacks_on[0],
                s.name
            )
        })
        .collect()
}

/// A routing set, loaded and checked.
pub struct RoutingSet {
    pub name: String,
    pub dir: PathBuf,
    pub file: SetFile,
    /// Some template mentions `active`. A set whose templates don't runs on
    /// every link from the router's first step, so staged applies can't
    /// hold its sessions back.
    pub uses_active: bool,
    env: Environment<'static>,
}

impl RoutingSet {
    /// Load routing/<name>/ from the lab: set.yaml valid, every template
    /// (`<role>.conf.j2`) free of syntax errors.
    pub fn open(lab: &Lab, name: &str) -> Result<RoutingSet> {
        check_name(name).with_context(|| format!("routing set {name:?}"))?;
        let dir = lab.root.join(ROUTING_DIR).join(name);
        if !dir.is_dir() {
            let have = list(lab)?;
            bail!(
                "no routing set {name:?} in {} (available: {})",
                lab.root.join(ROUTING_DIR).display(),
                if have.is_empty() {
                    "none".to_string()
                } else {
                    have.join(", ")
                }
            );
        }
        let set_file = dir.join(SET_FILE);
        if !set_file.is_file() {
            bail!("{} is missing: {SET_FILE}", dir.display());
        }
        let text = fs::read_to_string(&set_file)
            .with_context(|| format!("reading {}", set_file.display()))?;
        let file: SetFile =
            serde_norway::from_str(&text).with_context(|| format!("in {}", set_file.display()))?;

        let mut env = render::environment();
        let mut uses_active = false;
        let mut templates: Vec<String> = fs::read_dir(&dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|f| f.ends_with(TEMPLATE_SUFFIX))
            .collect();
        templates.sort();
        for file_name in templates {
            let path = dir.join(&file_name);
            let source =
                fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            uses_active |= source.contains(".active");
            env.add_template_owned(file_name, source)
                .with_context(|| format!("in template {}", path.display()))?;
        }
        Ok(RoutingSet {
            name: name.to_string(),
            dir,
            file,
            uses_active,
            env,
        })
    }
}

/// The built lab's build/routers.json, checked for its format.
pub fn load_inventory(lab: &Lab) -> Result<serde_json::Value> {
    let inventory_file = lab.build_dir().join(INVENTORY_FILE);
    if !inventory_file.is_file() {
        bail!(
            "{} has not been built yet (no {}); build it first",
            lab.name,
            inventory_file.display()
        );
    }
    let text = fs::read_to_string(&inventory_file)
        .with_context(|| format!("reading {}", inventory_file.display()))?;
    let inventory: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("reading {}", inventory_file.display()))?;
    if inventory["format"] != FORMAT {
        bail!(
            "{} has format {}, this program reads format {FORMAT}; build it again",
            inventory_file.display(),
            inventory["format"]
        );
    }
    Ok(inventory)
}

/// Names of the lab's routing sets (folders in routing/), sorted.
pub fn list(lab: &Lab) -> Result<Vec<String>> {
    let dir = lab.root.join(ROUTING_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut names: Vec<String> = fs::read_dir(&dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    Ok(names)
}

/// A `--var key=value` override. The value is read as YAML, so `true`,
/// `5` and `text` become a boolean, a number and a string.
pub fn parse_override(s: &str) -> Result<(String, serde_norway::Value)> {
    let (key, value) = s
        .split_once('=')
        .with_context(|| format!("--var {s:?}: expected KEY=VALUE"))?;
    let value: serde_norway::Value =
        serde_norway::from_str(value).with_context(|| format!("--var {s:?}: bad value"))?;
    Ok((key.trim().to_string(), value))
}

/// Daemons the lab's built daemons file starts (`name=yes`), plus the two
/// FRR always runs.
fn running_daemons(build: &Path) -> Result<Vec<String>> {
    let path = build.join("daemons");
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut names: Vec<String> = text
        .lines()
        .filter_map(|l| l.trim().strip_suffix("=yes"))
        .map(str::to_string)
        .collect();
    names.extend(["zebra".to_string(), "mgmtd".to_string()]);
    Ok(names)
}

fn to_value<T: serde::Serialize>(v: T) -> Value {
    Value::from(Serde(v))
}

/// Top-level commands that open a block (closed by `exit`), as FRR writes
/// them. Other top-level commands (`ip route`, `ip prefix-list`, ...) are
/// single lines.
const BLOCK_OPENERS: [&str; 16] = [
    "interface ",
    "int ",
    "router ",
    "route-map ",
    "vrf ",
    "line ",
    "key chain ",
    "segment-routing",
    "bfd",
    "mpls ",
    "pbr-map ",
    "nexthop-group ",
    "rpki",
    "affinity-map ",
    "evpn ",
    "srv6",
];

/// The base config without a final top-level `exit`: one that follows
/// nothing, another `exit`, or a top-level command that doesn't open a
/// block (`ip route ...` after the last section). It ends vtysh's
/// configuration mode, so the routing parts after it would be rejected.
fn drop_final_exit(base: &str) -> String {
    fn significant(l: &str) -> bool {
        let t = l.trim();
        !t.is_empty() && !t.starts_with('!')
    }
    let lines: Vec<&str> = base.lines().collect();
    let Some(last) = lines.iter().rposition(|l| significant(l)) else {
        return base.to_string();
    };
    let before = lines[..last].iter().rev().find(|l| significant(l));
    let top_level = |l: &str| {
        l == "exit"
            || (!l.starts_with(char::is_whitespace)
                && !BLOCK_OPENERS.iter().any(|o| l.starts_with(o)))
    };
    if lines[last] == "exit" && before.is_none_or(|l| top_level(l)) {
        let mut out: String = lines[..last].iter().map(|l| format!("{l}\n")).collect();
        for l in &lines[last + 1..] {
            out.push_str(l);
            out.push('\n');
        }
        out
    } else {
        base.to_string()
    }
}

/// `int X` written out as `interface X`, as FRR shows it. frr-reload.py
/// compares text, so `int lo` would be a different section from the running
/// `interface lo`: its addresses would be removed and added again.
fn full_interface_keyword(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|l| match l.strip_prefix("int ") {
            Some(rest) => format!("interface {rest}"),
            None => l.to_string(),
        })
        .collect()
}

/// Every IPv6 address (with or without /len) in its short form
/// (RFC 5952), as FRR shows it: 3fff:1:0133:0101::0101 becomes
/// 3fff:1:133:101::101. frr-reload.py compares text, so a padded address
/// would look different from the running one and be removed and added
/// again, taking the link down.
fn canonical_ipv6(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        while !rest.is_empty() {
            let start = rest
                .find(|c: char| !c.is_whitespace())
                .unwrap_or(rest.len());
            out.push_str(&rest[..start]);
            rest = &rest[start..];
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let word = &rest[..end];
            let (addr, len) = match word.split_once('/') {
                Some((a, l)) => (a, Some(l)),
                None => (word, None),
            };
            match addr.parse::<std::net::Ipv6Addr>() {
                Ok(a) if addr.contains(':') => {
                    out.push_str(&a.to_string());
                    if let Some(l) = len {
                        out.push('/');
                        out.push_str(l);
                    }
                }
                _ => out.push_str(word),
            }
            rest = &rest[end..];
        }
    }
    out
}

/// One router's full config: its base config, then each set's part.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub router: String,
    pub container: String,
    pub text: String,
}

/// Renders routers' full configs: base config, then each set's part, with
/// `sets` stacked in order. Prepared once (sets, knobs, router list), then
/// used per router; nothing is written.
pub struct Renderer<'a> {
    sets: &'a [RoutingSet],
    set_vars: Vec<Value>,
    routers_json: Vec<serde_json::Value>,
    routers: Value,
    by_name: Value,
    lab_vars: Value,
    build: PathBuf,
}

impl<'a> Renderer<'a> {
    /// Check the sets against the built lab and prepare to render.
    /// `overrides` replace knob defaults in every set that has the knob; a
    /// knob no set has is an error (likely a typo). With no sets, renders
    /// the base configs (no routing), as `routing clear` puts back.
    pub fn new(
        lab: &Lab,
        sets: &'a [RoutingSet],
        overrides: &[(String, serde_norway::Value)],
    ) -> Result<Renderer<'a>> {
        for (i, s) in sets.iter().enumerate() {
            if sets[..i].iter().any(|t| t.name == s.name) {
                bail!("routing set {} is given twice", s.name);
            }
        }

        let build = lab.build_dir();
        let inventory = load_inventory(lab)?;

        let daemons = running_daemons(&build)?;
        for s in sets {
            let missing: Vec<&str> = s
                .file
                .needs
                .iter()
                .filter(|d| !daemons.contains(d))
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                bail!(
                    "routing set {} needs {}, but the lab's daemons file doesn't start it; \
                     turn it on in templates/daemons, then destroy, build and deploy",
                    s.name,
                    missing.join(", ")
                );
            }
        }

        // Knobs for each set: its defaults, with overrides applied.
        let mut set_vars: Vec<BTreeMap<String, serde_norway::Value>> =
            sets.iter().map(|s| s.file.vars.clone()).collect();
        for (key, value) in overrides {
            let mut used = false;
            for vars in set_vars.iter_mut() {
                if let Some(v) = vars.get_mut(key) {
                    *v = value.clone();
                    used = true;
                }
            }
            if !used {
                let known: Vec<&str> = sets
                    .iter()
                    .flat_map(|s| s.file.vars.keys())
                    .map(String::as_str)
                    .collect();
                bail!(
                    "--var {key}: no routing set given has a knob called {key:?} (knobs: {})",
                    if known.is_empty() {
                        "none".to_string()
                    } else {
                        known.join(", ")
                    }
                );
            }
        }
        let set_vars: Vec<Value> = set_vars.iter().map(|v| Value::from(Serde(v))).collect();

        let routers_json = inventory["routers"]
            .as_array()
            .context("routers.json has no routers")?
            .clone();
        // Every set needs a template for every router role in the lab.
        let mut roles: Vec<&str> = routers_json
            .iter()
            .filter_map(|r| r["role"].as_str())
            .collect();
        roles.sort();
        roles.dedup();
        for set in sets {
            let missing: Vec<String> = roles
                .iter()
                .map(|r| format!("{r}{TEMPLATE_SUFFIX}"))
                .filter(|f| set.env.get_template(f).is_err())
                .collect();
            if !missing.is_empty() {
                bail!("{} is missing: {}", set.dir.display(), missing.join(", "));
            }
        }
        let routers = Value::from(Serde(&routers_json));
        let by_name = to_value(
            routers_json
                .iter()
                .map(|r| (r["name"].as_str().unwrap_or_default(), r))
                .collect::<BTreeMap<_, _>>(),
        );
        // The lab-wide variables base templates see, and a few more: the
        // workloads too, so a set can find a collector (e.g. BMP).
        let no_workloads = serde_json::Value::Array(Vec::new());
        // Everything at the top of routers.json but its format, the image
        // and the routers: lab, topology, the topology's own (butterfly:
        // pods, planes, spines_per_plane), ipv6_prefix, management.
        let top = inventory
            .as_object()
            .context("routers.json is not an object")?;
        let lab_vars = to_value(
            top.iter()
                .filter(|(k, _)| !["format", "image", "routers", "workloads"].contains(&k.as_str()))
                .map(|(k, v)| (k.as_str(), v))
                .chain([(
                    "workloads",
                    inventory.get("workloads").unwrap_or(&no_workloads),
                )])
                .collect::<BTreeMap<_, _>>(),
        );
        Ok(Renderer {
            sets,
            set_vars,
            routers_json,
            routers,
            by_name,
            lab_vars,
            build,
        })
    }

    /// The lab's routers, as in routers.json.
    pub fn routers(&self) -> &[serde_json::Value] {
        &self.routers_json
    }

    /// Render router number `index` (in routers.json order). Each of its
    /// interfaces gets `active`: whether `active(router, interface)` says
    /// routing should run on it in this step. Templates skip inactive
    /// interfaces (`{% for i in interfaces if i.active %}`).
    pub fn render(
        &self,
        index: usize,
        active: &dyn Fn(&serde_json::Value, &serde_json::Value) -> bool,
    ) -> Result<Rendered> {
        let r = &self.routers_json[index];
        let name = r["name"]
            .as_str()
            .context("router without a name in routers.json")?;
        let role = r["role"]
            .as_str()
            .context("router without a role in routers.json")?;
        let container = r["container"].as_str().unwrap_or_default().to_string();
        let config = self.build.join(r["config"].as_str().unwrap_or_default());
        let base = fs::read_to_string(&config)
            .with_context(|| format!("reading {name}'s base config {}", config.display()))?;
        let mut text = drop_final_exit(&base);
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let mut with_active = r.clone();
        if let Some(list) = with_active["interfaces"].as_array_mut() {
            for i in list {
                let on = active(r, i);
                i["active"] = serde_json::Value::Bool(on);
            }
        }
        let router = Value::from(Serde(&with_active));
        for (set, vars) in self.sets.iter().zip(&self.set_vars) {
            let file = format!("{role}.conf.j2");
            // Earlier maps win; no names overlap anyway.
            let ctx = merge_maps([
                context! {
                    routers => self.routers.clone(),
                    by_name => self.by_name.clone(),
                    vars => vars.clone(),
                },
                router.clone(),
                self.lab_vars.clone(),
            ]);
            let part = set.env.get_template(&file)?.render(ctx).with_context(|| {
                format!("rendering routing set {} ({file}) for {name}", set.name)
            })?;
            text.push_str(&format!("!\n! routing set: {}\n!\n", set.name));
            text.push_str(&part);
            if !text.ends_with('\n') {
                text.push('\n');
            }
        }
        let text = canonical_ipv6(&full_interface_keyword(&text));
        Ok(Rendered {
            router: name.to_string(),
            container,
            text,
        })
    }

    /// Every router, routing on every interface.
    pub fn render_all(&self) -> Result<Vec<Rendered>> {
        (0..self.routers_json.len())
            .map(|i| self.render(i, &|_, _| true))
            .collect()
    }
}

/// Render the full config of every router in the built lab, with `sets`
/// stacked in order and routing on every interface. See Renderer::new.
pub fn render(
    lab: &Lab,
    sets: &[RoutingSet],
    overrides: &[(String, serde_norway::Value)],
) -> Result<Vec<Rendered>> {
    Renderer::new(lab, sets, overrides)?.render_all()
}

/// Write rendered configs to build/routing/<router>.conf, replacing what
/// was there. Returns the folder.
pub fn write(lab: &Lab, rendered: &[Rendered]) -> Result<PathBuf> {
    let dir = lab.build_dir().join(ROUTING_DIR);
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    for r in rendered {
        let path = dir.join(format!("{}.conf", r.router));
        fs::write(&path, &r.text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_exit() {
        let base = "int lo\n ip address 10.0.0.1/32\nexit\n!\nexit\n";
        assert_eq!(
            drop_final_exit(base),
            "int lo\n ip address 10.0.0.1/32\nexit\n!\n"
        );
        // An exit closing a section stays.
        let base = "frr defaults datacenter\n!\ninterface lo\nexit\n!\n";
        assert_eq!(drop_final_exit(base), base);
        let base = "interface eth01\n description x\nexit\n";
        assert_eq!(drop_final_exit(base), base);
        assert_eq!(drop_final_exit("exit\n"), "");
        // After top-level lines that follow the last section (leaf static
        // routes to its workloads).
        let base =
            "int lo\n ip address 10.0.0.1/32\nexit\n!\nip route 10.12.1.0/32 3fff::1\n!\nexit\n";
        assert_eq!(
            drop_final_exit(base),
            "int lo\n ip address 10.0.0.1/32\nexit\n!\nip route 10.12.1.0/32 3fff::1\n!\n"
        );
        // An empty section's exit stays.
        for opener in ["router isis x", "route-map a permit 10", "bfd"] {
            let base = format!("ip route 10.0.0.0/8 blackhole\n{opener}\nexit\n");
            assert_eq!(drop_final_exit(&base), base);
        }
    }

    #[test]
    fn interface_keyword() {
        let t = "int lo\n ip address 10.0.0.1/32\nexit\ninterface eth01\n description int x\n";
        let want =
            "interface lo\n ip address 10.0.0.1/32\nexit\ninterface eth01\n description int x\n";
        assert_eq!(full_interface_keyword(t), want);
    }

    #[test]
    fn ipv6_short_form() {
        let t = "interface eth01\n ipv6 address 3fff:1:0133:0101::0101/64\n\
                 neighbor 3fff:0010:0010:0133::0133 remote-as 65001\n\
                 net 49.0001.0010.0010.0101.00\n ip address 10.10.1.1/32\n description to sp0133\n";
        let want = "interface eth01\n ipv6 address 3fff:1:133:101::101/64\n\
                    neighbor 3fff:10:10:133::133 remote-as 65001\n\
                    net 49.0001.0010.0010.0101.00\n ip address 10.10.1.1/32\n description to sp0133\n";
        assert_eq!(canonical_ipv6(t), want);
    }

    #[test]
    fn overrides() {
        let (k, v) = parse_override("advertise_passive_only=false").unwrap();
        assert_eq!(k, "advertise_passive_only");
        assert_eq!(v, serde_norway::Value::Bool(false));
        assert_eq!(
            parse_override("n=5").unwrap().1,
            serde_norway::Value::from(5)
        );
        assert_eq!(
            parse_override("s=text").unwrap().1,
            serde_norway::Value::from("text")
        );
        assert!(parse_override("novalue").is_err());
    }
}
