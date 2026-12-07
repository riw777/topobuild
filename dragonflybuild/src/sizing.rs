//! dragonflybuild's settings in lab.yaml, checked: routers per group,
//! global ports per router, and the number of groups (definitions.txt,
//! "sizing").

use anyhow::{Result, bail};
use serde::Deserialize;

/// Labs above this many routers get a warning.
pub const WARN_ROUTERS: u32 = 512;
/// Labs above this many routers are refused (the butterfly's largest).
pub const MAX_ROUTERS: u32 = 1280;
/// Groups are written with two digits.
pub const MAX_GROUPS: u32 = 99;

/// lab.yaml, as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DragonflySettings {
    pub routers_per_group: u32,
    pub global_per_router: u32,
    /// Default: routers_per_group x global_per_router + 1.
    #[serde(default)]
    pub groups: Option<u32>,
}

impl Default for DragonflySettings {
    /// A new lab: 9 groups of 4 routers, 36 routers.
    fn default() -> Self {
        DragonflySettings {
            routers_per_group: 4,
            global_per_router: 2,
            groups: None,
        }
    }
}

/// A lab's size, checked, with the default filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// a: routers per group.
    pub routers: u32,
    /// h: global ports per router.
    pub global: u32,
    /// G
    pub groups: u32,
}

fn range(what: &str, v: u32, lo: u32, hi: u32) -> Result<()> {
    if !(lo..=hi).contains(&v) {
        bail!("{what}: {v} is out of range; must be {lo}-{hi}");
    }
    Ok(())
}

impl Size {
    pub fn new(s: &DragonflySettings) -> Result<Size> {
        range("routers_per_group", s.routers_per_group, 2, 16)?;
        range("global_per_router", s.global_per_router, 1, 8)?;
        let most = (s.routers_per_group * s.global_per_router + 1).min(MAX_GROUPS);
        let groups = s.groups.unwrap_or(most);
        if s.groups.is_none() && most < s.routers_per_group * s.global_per_router + 1 {
            bail!(
                "groups: the default ({} = routers_per_group x global_per_router + 1) is \
                 more than {MAX_GROUPS}; set groups",
                s.routers_per_group * s.global_per_router + 1
            );
        }
        if !(2..=most).contains(&groups) {
            bail!(
                "groups: {groups} is out of range; must be 2-{most} (each group has \
                 routers_per_group x global_per_router global ports, one per other group{})",
                if most == MAX_GROUPS {
                    ", and groups are two digits"
                } else {
                    ""
                }
            );
        }
        let size = Size {
            routers: s.routers_per_group,
            global: s.global_per_router,
            groups,
        };
        if size.total_routers() > MAX_ROUTERS {
            bail!(
                "{} routers is too many; at most {MAX_ROUTERS}",
                size.total_routers()
            );
        }
        Ok(size)
    }

    pub fn total_routers(&self) -> u32 {
        self.groups * self.routers
    }

    pub fn local_links(&self) -> u32 {
        self.groups * self.routers * (self.routers - 1) / 2
    }

    pub fn global_links(&self) -> u32 {
        self.groups * (self.groups - 1) / 2
    }

    /// Global ports per group in use: one per other group.
    pub fn global_ports_used(&self) -> u32 {
        self.groups - 1
    }

    /// A warning for labs over WARN_ROUTERS.
    pub fn warning(&self) -> Option<String> {
        (self.total_routers() > WARN_ROUTERS).then(|| {
            format!(
                "warning: {} routers; dragonflybuild labs are meant to stay around 256, {} at most",
                self.total_routers(),
                WARN_ROUTERS
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(a: u32, h: u32, g: Option<u32>) -> Result<Size> {
        Size::new(&DragonflySettings {
            routers_per_group: a,
            global_per_router: h,
            groups: g,
        })
    }

    /// The table in definitions.txt, "sizing".
    #[test]
    fn examples() {
        for (a, h, groups, routers, local, global) in [
            (4, 1, 5, 20, 30, 10),
            (4, 2, 9, 36, 54, 36),
            (6, 3, 19, 114, 285, 171),
            (8, 2, 17, 136, 476, 136),
            (8, 4, 33, 264, 924, 528),
        ] {
            let z = size(a, h, None).unwrap();
            assert_eq!(
                (
                    z.groups,
                    z.total_routers(),
                    z.local_links(),
                    z.global_links()
                ),
                (groups, routers, local, global)
            );
        }
        assert_eq!(
            Size::new(&DragonflySettings::default())
                .unwrap()
                .total_routers(),
            36
        );
    }

    #[test]
    fn limits() {
        let e = |r: Result<Size>| format!("{:#}", r.unwrap_err());
        assert!(e(size(1, 2, None)).contains("routers_per_group"));
        assert!(e(size(17, 2, None)).contains("routers_per_group"));
        assert!(e(size(4, 0, None)).contains("global_per_router"));
        assert!(e(size(4, 9, None)).contains("global_per_router"));
        assert!(e(size(4, 2, Some(1))).contains("2-9"));
        assert!(e(size(4, 2, Some(10))).contains("2-9"));
        assert!(size(4, 2, Some(2)).is_ok());
        // 16 x 8 + 1 = 129 groups: more than two digits.
        assert!(e(size(16, 8, None)).contains("set groups"));
        assert!(e(size(16, 8, Some(100))).contains("two digits"));
        // 99 x 16 = 1584 routers.
        assert!(e(size(16, 8, Some(99))).contains("too many"));
        assert!(size(16, 8, Some(80)).unwrap().warning().is_some());
        assert!(size(4, 2, None).unwrap().warning().is_none());
    }
}
