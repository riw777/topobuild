//! Log folders in the lab, kept after `destroy`:
//!
//! - `logs/frr/<router>/frr.log`, bound into each router at /var/log/frr,
//!   where the base templates' `log file` line writes;
//! - `logs/workloads/<workload>/`, bound into workloads whose kind has a
//!   `logs:` folder (a collector's output, say).
//!
//! FRR runs as its own user (uid 100 in the FRR image) and creates log
//! files readable only by that user. So topobuild creates `frr.log` first,
//! as the lab's owner, writable by anyone: FRR appends to the file it finds
//! and the owner can read it. The folders are writable by anyone too, so
//! other files still get written (but belong to the container's user).

use anyhow::{Context, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Folder in the lab holding one folder per router. (logs/ also holds
/// routing-apply.csv, which stays put.)
pub const LOGS_DIR: &str = "logs/frr";
/// Where `deploy` moves the previous run's logs.
pub const PREVIOUS_DIR: &str = "logs/frr.previous";
/// Folder in the lab holding one folder per workload with a `logs:` folder.
pub const WORKLOAD_LOGS_DIR: &str = "logs/workloads";
/// Where `deploy` moves the previous run's workload output.
pub const WORKLOAD_PREVIOUS_DIR: &str = "logs/workloads.previous";
/// The file the base templates log to.
pub const LOG_FILE: &str = "frr.log";

/// Create the log folder and an empty log file for each router that has
/// none yet. Existing files are left as they are.
pub fn prepare<'a>(lab_root: &Path, routers: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let logs = lab_root.join(LOGS_DIR);
    for router in routers {
        let dir = logs.join(router);
        if !dir.exists() {
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            set_mode(&dir, 0o777)?;
        }
        let file = dir.join(LOG_FILE);
        if !file.exists() {
            fs::write(&file, "").with_context(|| format!("creating {}", file.display()))?;
            set_mode(&file, 0o666)?;
        }
    }
    Ok(())
}

/// Create the output folder of each workload named (those whose kind has
/// a `logs:` folder) that has none yet.
pub fn prepare_workloads<'a>(
    lab_root: &Path,
    workloads: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    let logs = lab_root.join(WORKLOAD_LOGS_DIR);
    for w in workloads {
        let dir = logs.join(w);
        if !dir.exists() {
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            set_mode(&dir, 0o777)?;
        }
    }
    Ok(())
}

/// Move the routers' logs and the workloads' output, where anything was
/// written, to `logs/frr.previous` and `logs/workloads.previous`
/// (replacing the ones before), so a new run starts empty. Returns where
/// they went.
pub fn set_aside(lab_root: &Path) -> Result<Vec<PathBuf>> {
    let mut moved = Vec::new();
    for (dir, previous) in [
        (LOGS_DIR, PREVIOUS_DIR),
        (WORKLOAD_LOGS_DIR, WORKLOAD_PREVIOUS_DIR),
    ] {
        let logs = lab_root.join(dir);
        if !has_content(&logs)? {
            continue;
        }
        let previous = lab_root.join(previous);
        if previous.exists() {
            fs::remove_dir_all(&previous)
                .with_context(|| format!("removing {}", previous.display()))?;
        }
        fs::rename(&logs, &previous)
            .with_context(|| format!("moving {} to {}", logs.display(), previous.display()))?;
        moved.push(previous);
    }
    Ok(moved)
}

/// Whether any file under `dir` (one level of per-container folders) is
/// non-empty.
fn has_content(dir: &Path) -> Result<bool> {
    if !dir.exists() {
        return Ok(false);
    }
    for router in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let router = router?.path();
        if !router.is_dir() {
            continue;
        }
        for f in fs::read_dir(&router)? {
            if f?.metadata()?.len() > 0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn set_mode(path: &Path, mode: u32) -> Result<()> {
    // Explicitly, whatever the umask.
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting permissions on {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_and_set_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        prepare(root, ["le0101", "sp0133"]).unwrap();
        let f = root.join("logs/frr/le0101/frr.log");
        assert_eq!(
            fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o666
        );
        let d = root.join("logs/frr/le0101");
        assert_eq!(
            fs::metadata(&d).unwrap().permissions().mode() & 0o777,
            0o777
        );

        // Nothing logged yet: nothing to set aside.
        assert!(set_aside(root).unwrap().is_empty());

        fs::write(&f, "a line\n").unwrap();
        prepare(root, ["le0101"]).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "a line\n", "kept");

        prepare_workloads(root, ["wk01100"]).unwrap();
        fs::write(root.join("logs/workloads/wk01100/out.json"), "{}").unwrap();
        assert_eq!(
            set_aside(root).unwrap(),
            [root.join(PREVIOUS_DIR), root.join(WORKLOAD_PREVIOUS_DIR)]
        );
        assert!(
            root.join("logs/workloads.previous/wk01100/out.json")
                .exists()
        );
        assert!(!root.join(LOGS_DIR).exists());
        assert!(root.join("logs/frr.previous/le0101/frr.log").exists());

        // The next set-aside replaces the previous one.
        prepare(root, ["le0102"]).unwrap();
        fs::write(root.join("logs/frr/le0102/frr.log"), "b\n").unwrap();
        set_aside(root).unwrap();
        assert!(root.join("logs/frr.previous/le0102/frr.log").exists());
        assert!(!root.join("logs/frr.previous/le0101").exists());
    }
}
