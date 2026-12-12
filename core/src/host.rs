//! Host checks for running a lab.
//!
//! The kernel's IPv6 neighbor table is shared by every network namespace on
//! the host, so all routers in all running labs draw from one limit
//! (net.ipv6.neigh.default.gc_thresh3, 1024 by default). When it fills,
//! sends fail with "sendto: Invalid argument" and the kernel logs
//! "neighbor table overflow!". A 2-pod lab already needs about 4,000 entries.

use std::fs;
use std::os::unix::fs::MetadataExt;

use anyhow::{Result, bail};

/// Settings that cover the largest topology (32 pods needs about 67,000).
pub const RECOMMENDED: [(&str, u32); 3] = [
    ("net.ipv6.neigh.default.gc_thresh1", 32768),
    ("net.ipv6.neigh.default.gc_thresh2", 65536),
    ("net.ipv6.neigh.default.gc_thresh3", 131072),
];

fn proc_path(key: &str) -> String {
    format!("/proc/sys/{}", key.replace('.', "/"))
}

fn read_setting(key: &str) -> Option<u32> {
    fs::read_to_string(proc_path(key)).ok()?.trim().parse().ok()
}

/// IPv6 neighbor entries a lab can use: each link end learns its peer's
/// global and link-local address, plus one management entry per router.
pub fn neighbor_entries_needed(links: usize, routers: usize) -> u32 {
    let total = links.saturating_mul(4).saturating_add(routers);
    u32::try_from(total).unwrap_or(u32::MAX)
}

/// Neighbor table thresholds that cover `needed` entries, never below
/// RECOMMENDED.
fn target_thresholds(needed: u32) -> [(&'static str, u32); 3] {
    let thresh3 = needed
        .checked_next_power_of_two()
        .unwrap_or(u32::MAX)
        .max(RECOMMENDED[2].1);
    let thresh2 = (thresh3 / 2).max(RECOMMENDED[1].1);
    let thresh1 = (thresh3 / 4).max(RECOMMENDED[0].1);
    [
        (RECOMMENDED[0].0, thresh1),
        (RECOMMENDED[1].0, thresh2),
        (RECOMMENDED[2].0, thresh3),
    ]
}

fn limit() -> Option<u32> {
    read_setting(RECOMMENDED[2].0)
}

fn fix_text(needed: u32) -> String {
    let set: Vec<String> = target_thresholds(needed)
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    format!(
        "Either deploy with sudo (`deploy` run as root raises the limits until \
         reboot), or set them yourself as root:\n\
         \n    sysctl -w {}\n\
         \nTo keep them across reboots:\n\
         \n    printf '%s\\n' {} | sudo tee /etc/sysctl.d/90-topobuild.conf\n",
        set.join(" "),
        set.iter()
            .map(|s| format!("'{}'", s.replace('=', " = ")))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// A warning to show if the host's neighbor table is too small, or None if
/// it is big enough (or the limit can't be read).
pub fn neighbor_table_warning(needed: u32) -> Option<String> {
    let limit = limit()?;
    (limit < needed).then(|| {
        format!(
            "warning: this lab needs up to {needed} IPv6 neighbor entries, but the host \
             allows {limit} (net.ipv6.neigh.default.gc_thresh3); links will fail once the \
             table fills. {}",
            fix_text(needed)
        )
    })
}

fn running_as_root() -> bool {
    // /proc/self is owned by the effective user.
    fs::metadata("/proc/self")
        .map(|m| m.uid() == 0)
        .unwrap_or(false)
}

/// Make sure the neighbor table can hold `needed` entries. As root, raise
/// any setting below the target (never lowers one) and return what changed;
/// otherwise fail with instructions.
pub fn ensure_neighbor_limits(needed: u32) -> Result<Vec<String>> {
    let Some(current) = limit() else {
        return Ok(Vec::new()); // can't tell; let the deploy go ahead
    };
    if current >= needed {
        return Ok(Vec::new());
    }
    if !running_as_root() {
        bail!(
            "this lab needs up to {needed} IPv6 neighbor entries, but the host allows \
             {current} (net.ipv6.neigh.default.gc_thresh3); about half the links would \
             not work.\n\n{}",
            fix_text(needed)
        );
    }
    let mut changed = Vec::new();
    for (key, want) in target_thresholds(needed) {
        let have = read_setting(key).unwrap_or(0);
        if have < want {
            fs::write(proc_path(key), want.to_string())
                .map_err(|e| anyhow::anyhow!("setting {key}: {e}"))?;
            changed.push(format!("{key}: {have} -> {want}"));
        }
    }
    Ok(changed)
}

/// Number of containers (running or stopped) that containerlab created for
/// lab `name`, or None if Docker can't be asked. containerlab labels every
/// container `containerlab=<lab name>`. (Its clab-<name>/ folder is no
/// guide: `containerlab destroy` leaves it behind.)
pub fn lab_containers(name: &str) -> Option<usize> {
    let out = std::process::Command::new("docker")
        .args([
            "ps",
            "-aq",
            "--filter",
            &format!("label=containerlab={name}"),
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).lines().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn needed_entries() {
        // 2 butterfly pods: 1024 links, 2048 ends, x2 addresses, + 80 routers
        assert_eq!(neighbor_entries_needed(1024, 80), 4176);
    }

    #[test]
    fn proc_paths() {
        assert_eq!(
            proc_path("net.ipv6.neigh.default.gc_thresh3"),
            "/proc/sys/net/ipv6/neigh/default/gc_thresh3"
        );
    }

    #[test]
    fn thresholds_scale_above_recommended() {
        assert_eq!(target_thresholds(4176), RECOMMENDED);
        let big = target_thresholds(165_120);
        assert_eq!(big[0].1, 65536);
        assert_eq!(big[1].1, 131072);
        assert_eq!(big[2].1, 262144);
    }
}
