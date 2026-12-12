//! A lab folder: templates/ (input, the user's) and build/ (output, ours).
//! See docs/lab-format.md.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use minijinja::Environment;
use minijinja::value::Serde;

use crate::clab;
use crate::fabric::Topology;
use crate::inventory::{INVENTORY_FILE, Inventory};
use crate::render::{self, TemplateVars, WorkloadVars};
use crate::settings::{SETTINGS_FILE, Settings};
use crate::starters::Starter;
use crate::workloads::{KIND_FILE, Kind, ROUTES_DIR, WORKLOADS_DIR, WORKLOADS_FILE};

/// The kinds a lab's workloads use, by name.
pub type Kinds = BTreeMap<String, Kind>;

/// A rendered workload file: (workload, file name in build/, text).
type WorkloadFile = (String, String, String);

/// Files every lab's templates/ folder must contain, besides a
/// `<role>.conf.j2` for each router role its topology has (checked when
/// building).
pub const REQUIRED_FILES: [&str; 2] = ["daemons", "vtysh.conf"];

/// Files copied as they are into build/.
const COPIED_FILES: [&str; 2] = ["daemons", "vtysh.conf"];

#[derive(Debug)]
pub struct Lab {
    pub root: PathBuf,
    pub name: String,
    /// From lab.yaml.
    pub settings: Settings,
}

/// Lab names become containerlab lab names: letters, digits, - and _ only.
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!(
            "lab name {name:?} is not allowed: use letters, digits, '-' and '_' only \
             (the folder name is the lab name)"
        );
    }
    Ok(())
}

impl Lab {
    /// Open a lab folder, checking its name and that templates/ holds every
    /// required file (all missing files are reported together).
    pub fn open(path: &Path) -> Result<Lab> {
        let root = path
            .canonicalize()
            .with_context(|| format!("lab folder {} not found", path.display()))?;
        if !root.is_dir() {
            bail!("{} is not a folder", root.display());
        }
        let name = root
            .file_name()
            .and_then(|n| n.to_str())
            .with_context(|| format!("{} has no usable folder name", root.display()))?
            .to_string();
        check_name(&name)?;

        let settings_file = root.join(SETTINGS_FILE);
        let text = fs::read_to_string(&settings_file).with_context(|| {
            format!("reading {} (every lab needs one)", settings_file.display())
        })?;
        let settings =
            Settings::parse(&text).with_context(|| format!("in {}", settings_file.display()))?;

        let lab = Lab {
            root,
            name,
            settings,
        };
        let missing: Vec<&str> = REQUIRED_FILES
            .iter()
            .copied()
            .filter(|f| !lab.templates_dir().join(f).is_file())
            .collect();
        if !missing.is_empty() {
            bail!(
                "{} is missing: {}",
                lab.templates_dir().display(),
                missing.join(", ")
            );
        }
        Ok(lab)
    }

    /// Create a new lab folder at `path` with the starter's files, and
    /// lab.yaml with `settings` (its text, as the tool writes it). Refuses
    /// if `path` already exists. Parent folders are created if needed.
    pub fn create(path: &Path, starter: &Starter, settings: &str) -> Result<Lab> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .with_context(|| format!("{} has no usable folder name", path.display()))?;
        check_name(name)?;
        if path.exists() {
            bail!("{} already exists; choose a new folder", path.display());
        }

        let templates = path.join("templates");
        fs::create_dir_all(&templates)
            .with_context(|| format!("creating {}", templates.display()))?;
        for (file, text) in starter.files {
            fs::write(templates.join(file), text)
                .with_context(|| format!("writing {}", templates.join(file).display()))?;
        }
        for set in starter.routing {
            let dir = path.join(crate::routing::ROUTING_DIR).join(set.name);
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            for (file, text) in set.files {
                fs::write(dir.join(file), text)
                    .with_context(|| format!("writing {}", dir.join(file).display()))?;
            }
        }
        for kind in starter.workloads {
            let dir = path.join(WORKLOADS_DIR).join(kind.name);
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            for (file, text) in kind.files {
                fs::write(dir.join(file), text)
                    .with_context(|| format!("writing {}", dir.join(file).display()))?;
            }
        }
        if let Some(text) = starter.workloads_file {
            fs::write(path.join(WORKLOADS_FILE), text)
                .with_context(|| format!("writing {}", path.join(WORKLOADS_FILE).display()))?;
        }
        let settings_file = path.join(SETTINGS_FILE);
        fs::write(&settings_file, settings)
            .with_context(|| format!("writing {}", settings_file.display()))?;
        Lab::open(path)
    }

    pub fn templates_dir(&self) -> PathBuf {
        self.root.join("templates")
    }

    pub fn build_dir(&self) -> PathBuf {
        self.root.join("build")
    }

    /// Folder of workload kinds: workloads/<kind>/.
    pub fn kinds_dir(&self) -> PathBuf {
        self.root.join(WORKLOADS_DIR)
    }

    /// Folder of static route sets: routes/<name>.conf or .conf.j2.
    pub fn routes_dir(&self) -> PathBuf {
        self.root.join(ROUTES_DIR)
    }

    /// The file holding route set `name`: routes/<name>.conf, or
    /// routes/<name>.conf.j2 (a template, rendered for each workload).
    pub fn route_file(&self, name: &str) -> Result<PathBuf> {
        let plain = self.routes_dir().join(format!("{name}.conf"));
        let template = self.routes_dir().join(format!("{name}.conf.j2"));
        match (plain.is_file(), template.is_file()) {
            (true, false) => Ok(plain),
            (false, true) => Ok(template),
            (true, true) => bail!(
                "route set {name}: both {} and {} exist; keep one",
                plain.display(),
                template.display()
            ),
            (false, false) => bail!(
                "{WORKLOADS_FILE} names route set {name}, but there is no {} \
                 (or .conf.j2); routegen writes one",
                plain.display()
            ),
        }
    }

    /// Read kind.yaml of every kind the topology's workloads use, checking
    /// that each bound file is in the kind's folder.
    pub fn kinds(&self, topo: &Topology) -> Result<Kinds> {
        let mut kinds = Kinds::new();
        for w in &topo.workloads {
            if kinds.contains_key(&w.kind) {
                continue;
            }
            let dir = self.kinds_dir().join(&w.kind);
            let file = dir.join(KIND_FILE);
            let text =
                fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            let kind = Kind::parse(&text).with_context(|| format!("in {}", file.display()))?;
            for f in kind.binds.keys() {
                if !dir.join(f).is_file() {
                    bail!(
                        "{}: binds {f}, which is not in {}",
                        file.display(),
                        dir.display()
                    );
                }
            }
            kinds.insert(w.kind.clone(), kind);
        }
        Ok(kinds)
    }

    /// Every workload's bound files: (workload, file name in build, text).
    /// Templates (.j2) are rendered with the workload's variables.
    ///
    /// Workloads with a route set get its text as `static_routes` (an empty
    /// string otherwise). A kind whose templates never use `static_routes`
    /// but whose workloads have routes gives a warning, returned second.
    fn render_workloads(
        &self,
        topo: &Topology,
        kinds: &Kinds,
    ) -> Result<(Vec<WorkloadFile>, Vec<String>)> {
        let mut env = render::environment();
        let mut plain: BTreeMap<String, String> = BTreeMap::new();
        let mut uses_routes: BTreeMap<&str, bool> = BTreeMap::new();
        for (name, kind) in kinds {
            for f in kind.binds.keys() {
                let path = self.kinds_dir().join(name).join(f);
                let text = fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
                let key = format!("{name}/{f}");
                if f.ends_with(".j2") {
                    *uses_routes.entry(name).or_default() |= text.contains("static_routes");
                    env.add_template_owned(key, text)
                        .with_context(|| format!("in template {}", path.display()))?;
                } else {
                    plain.insert(key, text);
                }
            }
        }
        // Route sets: plain text, or templates rendered per workload.
        // Set name -> its text, or None for a template.
        let mut route_text: BTreeMap<&str, Option<String>> = BTreeMap::new();
        for set in topo.workloads.iter().filter_map(|w| w.routes.as_deref()) {
            if route_text.contains_key(set) {
                continue;
            }
            let path = self.route_file(set)?;
            let text =
                fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            if path.extension().is_some_and(|e| e == "j2") {
                env.add_template_owned(format!("{ROUTES_DIR}/{set}"), text)
                    .with_context(|| format!("in template {}", path.display()))?;
                route_text.insert(set, None);
            } else {
                route_text.insert(set, Some(text));
            }
        }
        let mut warnings = Vec::new();
        let mut warned: Vec<&str> = Vec::new();
        let mut out = Vec::new();
        let peers = topo.peers();
        for w in &topo.workloads {
            let name = w.name.clone();
            let vars = minijinja::Value::from(Serde(WorkloadVars::new(topo, &peers, w)));
            let routes = match w.routes.as_deref() {
                None => String::new(),
                Some(set) if route_text[set].is_some() => route_text[set].clone().unwrap(),
                Some(set) => env
                    .get_template(&format!("{ROUTES_DIR}/{set}"))
                    .and_then(|t| t.render(&vars))
                    .with_context(|| format!("rendering {ROUTES_DIR}/{set}.conf.j2 for {name}"))?,
            };
            if w.routes.is_some()
                && !uses_routes.get(w.kind.as_str()).copied().unwrap_or(false)
                && !warned.contains(&w.kind.as_str())
            {
                warned.push(&w.kind);
                warnings.push(format!(
                    "warning: workloads of kind {} have static routes, but no template in \
                     {WORKLOADS_DIR}/{}/ uses `static_routes`, so they go nowhere",
                    w.kind, w.kind
                ));
            }
            let vars = minijinja::value::merge_maps([
                minijinja::context! { static_routes => routes },
                vars,
            ]);
            for f in kinds[&w.kind].binds.keys() {
                let key = format!("{}/{f}", w.kind);
                let text = match plain.get(&key) {
                    Some(t) => t.clone(),
                    None => env
                        .get_template(&key)?
                        .render(&vars)
                        .with_context(|| format!("rendering {}/{key} for {name}", WORKLOADS_DIR))?,
                };
                out.push((name.clone(), Kind::output_name(f).to_string(), text));
            }
        }
        Ok((out, warnings))
    }

    /// Load the router templates of `roles` (`<role>.conf.j2`) into a
    /// rendering environment. Syntax errors are reported here, before
    /// anything is written.
    pub fn environment(&self, roles: &[&str]) -> Result<Environment<'static>> {
        let missing: Vec<String> = roles
            .iter()
            .map(|r| render::template_name(r))
            .filter(|f| !self.templates_dir().join(f).is_file())
            .collect();
        if !missing.is_empty() {
            bail!(
                "{} is missing: {}",
                self.templates_dir().display(),
                missing.join(", ")
            );
        }
        let mut env = render::environment();
        for role in roles {
            let file = render::template_name(role);
            let path = self.templates_dir().join(&file);
            let source =
                fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            env.add_template_owned(file, source)
                .with_context(|| format!("in template {}", path.display()))?;
        }
        Ok(env)
    }

    /// Render every router's frr.conf into build/configs/<router>/, each
    /// workload's files into build/workloads/<workload>/, write
    /// the containerlab topology to build/topology.clab.yaml and the router
    /// inventory to build/routers.json, and copy
    /// daemons and vtysh.conf into build/. Everything is rendered before
    /// anything is written, so a template error leaves build/ untouched.
    ///
    /// build/configs/ and build/workloads/ are replaced on each run, and build/routing/ (rendered
    /// routing configs, now stale) is removed. The rest of build/ is left
    /// alone (containerlab's own output lives there).
    /// `settings` are normally the lab's own, possibly with command-line
    /// overrides; `topo` must have been built from them.
    pub fn build(&self, topo: &Topology, settings: &Settings) -> Result<BuildSummary> {
        topo.validate()?;
        let env = self.environment(&topo.roles())?;
        let kinds = self.kinds(topo)?;
        let (workload_files, mut warnings) = self.render_workloads(topo, &kinds)?;
        warnings.extend(topo.warnings.iter().cloned());
        let peers = topo.peers();
        let mut rendered = Vec::with_capacity(topo.routers.len());
        for router in &topo.routers {
            let file = render::template_name(&router.role);
            let text = env
                .get_template(&file)?
                .render(Serde(TemplateVars::new(topo, &peers, router, &kinds)))
                .with_context(|| format!("rendering {} for {}", file, router.name))?;
            rendered.push((router.name.clone(), text));
        }
        let topology_yaml = clab::render_topology(&self.name, settings, topo, &kinds)?;
        let inventory = Inventory::new(&self.name, settings, topo, &kinds).to_json()?;

        let build = self.build_dir();
        let configs = build.join("configs");
        if configs.exists() {
            fs::remove_dir_all(&configs)
                .with_context(|| format!("removing {}", configs.display()))?;
        }
        let workloads_out = build.join(WORKLOADS_DIR);
        if workloads_out.exists() {
            fs::remove_dir_all(&workloads_out)
                .with_context(|| format!("removing {}", workloads_out.display()))?;
        }
        // Routing configs rendered from the previous build are stale now.
        let routing = build.join(crate::routing::ROUTING_DIR);
        if routing.exists() {
            fs::remove_dir_all(&routing)
                .with_context(|| format!("removing {}", routing.display()))?;
        }
        // A new build is deployed with base configs only.
        crate::applied::reset(self)?;
        for (name, text) in &rendered {
            let dir = configs.join(name);
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            fs::write(dir.join("frr.conf"), text)
                .with_context(|| format!("writing {}/frr.conf", dir.display()))?;
        }
        for (name, file, text) in &workload_files {
            let dir = workloads_out.join(name);
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            fs::write(dir.join(file), text)
                .with_context(|| format!("writing {}/{file}", dir.display()))?;
        }
        for f in COPIED_FILES {
            fs::copy(self.templates_dir().join(f), build.join(f))
                .with_context(|| format!("copying {f} into {}", build.display()))?;
        }
        // The topology binds each router's log folder: it must be there
        // before containerlab runs, whoever runs it.
        crate::logs::prepare(&self.root, rendered.iter().map(|(n, _)| n.as_str()))?;
        let with_logs: Vec<String> = topo
            .workloads
            .iter()
            .filter(|w| kinds[&w.kind].logs.is_some())
            .map(|w| w.name.clone())
            .collect();
        crate::logs::prepare_workloads(&self.root, with_logs.iter().map(String::as_str))?;
        let topology_file = build.join(clab::TOPOLOGY_FILE);
        fs::write(&topology_file, topology_yaml)
            .with_context(|| format!("writing {}", topology_file.display()))?;
        let inventory_file = build.join(INVENTORY_FILE);
        fs::write(&inventory_file, inventory)
            .with_context(|| format!("writing {}", inventory_file.display()))?;
        let plan_file = build.join(crate::plan::PLAN_FILE);
        fs::write(&plan_file, topo.plan.to_json()?)
            .with_context(|| format!("writing {}", plan_file.display()))?;
        Ok(BuildSummary {
            configs: rendered.len(),
            workloads: topo.workloads.len(),
            warnings,
            build_dir: build,
            topology_file,
            inventory_file,
        })
    }
}

#[derive(Debug)]
pub struct BuildSummary {
    pub configs: usize,
    pub workloads: usize,
    /// Things worth saying that don't stop the build.
    pub warnings: Vec<String>,
    pub build_dir: PathBuf,
    pub topology_file: PathBuf,
    pub inventory_file: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["baseline", "lab-01", "bad_as", "A1"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "my lab", "lab.1", "lab/1", "läb"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
