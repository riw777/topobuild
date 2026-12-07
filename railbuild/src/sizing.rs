//! railbuild's settings in lab.yaml, checked: the size of each tier and
//! whether a server's NICs are linked (definitions.txt, "sizing").

use anyhow::{Result, bail};
use serde::Deserialize;

/// Most ports any device uses (eth01-eth64).
pub const MAX_PORTS: u32 = 64;
/// Labs above this many routers get a warning.
pub const WARN_ROUTERS: u32 = 512;
/// Labs above this many routers are refused (the butterfly's largest).
pub const MAX_ROUTERS: u32 = 1280;

/// lab.yaml, as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RailSettings {
    pub groups: u32,
    pub servers_per_group: u32,
    pub nics_per_server: u32,
    pub planes: u32,
    pub fabric_per_plane: u32,
    /// Default: on for rail-only, else off.
    #[serde(default)]
    pub server_links: Option<bool>,
}

impl Default for RailSettings {
    /// A new lab: multi-plane, 88 routers.
    fn default() -> Self {
        RailSettings {
            groups: 2,
            servers_per_group: 8,
            nics_per_server: 4,
            planes: 2,
            fabric_per_plane: 4,
            server_links: None,
        }
    }
}

/// A lab's size, checked, with defaults filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// G
    pub groups: u32,
    /// S
    pub servers: u32,
    /// R: NICs per server, = rails.
    pub rails: u32,
    /// P
    pub planes: u32,
    /// U: fabric routers per plane; 0 = rail-only.
    pub fabric: u32,
    pub server_links: bool,
}

/// What the settings make: follows from planes and fabric_per_plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    RailOnly,
    RailOptimized,
    MultiPlane,
}

impl Variant {
    pub fn name(self) -> &'static str {
        match self {
            Variant::RailOnly => "rail-only",
            Variant::RailOptimized => "rail-optimized",
            Variant::MultiPlane => "multi-plane",
        }
    }
}

fn range(what: &str, v: u32, lo: u32, hi: u32) -> Result<()> {
    if !(lo..=hi).contains(&v) {
        bail!("{what}: {v} is out of range; must be {lo}-{hi}");
    }
    Ok(())
}

impl Size {
    pub fn new(s: &RailSettings) -> Result<Size> {
        range("groups", s.groups, 1, 16)?;
        range("servers_per_group", s.servers_per_group, 1, 32)?;
        range("nics_per_server", s.nics_per_server, 1, 8)?;
        range("planes", s.planes, 1, 8)?;
        range("fabric_per_plane", s.fabric_per_plane, 0, 16)?;
        if s.fabric_per_plane == 0 && s.groups > 1 {
            bail!(
                "groups: {} with fabric_per_plane: 0 (rail-only): nothing would join the \
                 groups; use groups: 1, or a fabric tier",
                s.groups
            );
        }
        let size = Size {
            groups: s.groups,
            servers: s.servers_per_group,
            rails: s.nics_per_server,
            planes: s.planes,
            fabric: s.fabric_per_plane,
            server_links: s.server_links.unwrap_or(s.fabric_per_plane == 0),
        };
        let spine_ports = size.servers + size.fabric;
        if spine_ports > MAX_PORTS {
            bail!(
                "each rail switch would use {spine_ports} ports (servers_per_group + \
                 fabric_per_plane); at most {MAX_PORTS}"
            );
        }
        let fabric_ports = size.groups * size.rails;
        if size.fabric > 0 && fabric_ports > MAX_PORTS {
            bail!(
                "each fabric router would use {fabric_ports} ports (groups x \
                 nics_per_server); at most {MAX_PORTS}"
            );
        }
        if size.routers() > MAX_ROUTERS {
            bail!(
                "{} routers is too many; at most {MAX_ROUTERS}",
                size.routers()
            );
        }
        Ok(size)
    }

    pub fn variant(&self) -> Variant {
        if self.fabric == 0 {
            Variant::RailOnly
        } else if self.planes == 1 {
            Variant::RailOptimized
        } else {
            Variant::MultiPlane
        }
    }

    pub fn nics(&self) -> u32 {
        self.groups * self.servers * self.rails
    }

    pub fn rail_switches(&self) -> u32 {
        self.planes * self.groups * self.rails
    }

    pub fn fabric_routers(&self) -> u32 {
        self.planes * self.fabric
    }

    pub fn routers(&self) -> u32 {
        self.nics() + self.rail_switches() + self.fabric_routers()
    }

    /// Ports a NIC uses: one per plane, then its server links.
    pub fn nic_ports(&self) -> u32 {
        self.planes + if self.server_links { self.rails - 1 } else { 0 }
    }

    /// A warning for labs over WARN_ROUTERS.
    pub fn warning(&self) -> Option<String> {
        (self.routers() > WARN_ROUTERS).then(|| {
            format!(
                "warning: {} routers; railbuild labs are meant to stay around 256, {} at most",
                self.routers(),
                WARN_ROUTERS
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(g: u32, s: u32, r: u32, p: u32, u: u32) -> Result<Size> {
        Size::new(&RailSettings {
            groups: g,
            servers_per_group: s,
            nics_per_server: r,
            planes: p,
            fabric_per_plane: u,
            server_links: None,
        })
    }

    /// The table in definitions.txt, "sizing".
    #[test]
    fn examples() {
        for (g, s, r, p, u, nics, rails, fab, total, variant) in [
            (2, 8, 4, 2, 4, 64, 16, 8, 88, Variant::MultiPlane),
            (4, 8, 8, 2, 8, 256, 64, 16, 336, Variant::MultiPlane),
            (4, 16, 4, 1, 8, 256, 16, 8, 280, Variant::RailOptimized),
            (1, 32, 8, 1, 0, 256, 8, 0, 264, Variant::RailOnly),
        ] {
            let z = size(g, s, r, p, u).unwrap();
            assert_eq!(
                (z.nics(), z.rail_switches(), z.fabric_routers(), z.routers()),
                (nics, rails, fab, total)
            );
            assert_eq!(z.variant(), variant);
            assert_eq!(z.server_links, u == 0);
        }
        assert_eq!(Size::new(&RailSettings::default()).unwrap().routers(), 88);
        assert_eq!(size(1, 32, 8, 1, 0).unwrap().nic_ports(), 8);
    }

    #[test]
    fn limits() {
        let e = |r: Result<Size>| format!("{:#}", r.unwrap_err());
        assert!(e(size(0, 8, 4, 2, 4)).contains("groups"));
        assert!(e(size(2, 8, 9, 2, 4)).contains("nics_per_server"));
        assert!(e(size(2, 8, 4, 9, 4)).contains("planes"));
        assert!(e(size(2, 8, 4, 2, 17)).contains("fabric_per_plane"));
        assert!(e(size(2, 8, 4, 1, 0)).contains("rail-only"));
        assert!(e(size(1, 32, 4, 1, 33)).contains("fabric_per_plane"));
        // 32 servers + 16 fabric = 48 ports: fine; 16 groups x 8 rails
        // = 128 fabric ports: not.
        assert!(size(1, 32, 4, 1, 16).is_ok());
        assert!(e(size(16, 1, 8, 1, 1)).contains("fabric router"));
        // Too many routers: 16 x 32 x 4 NICs alone is 2048.
        assert!(e(size(16, 32, 4, 1, 1)).contains("too many"));
        assert!(size(2, 32, 8, 2, 8).unwrap().warning().is_some());
        assert!(size(2, 8, 4, 2, 4).unwrap().warning().is_none());
    }
}
