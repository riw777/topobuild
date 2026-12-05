//! Topology sizing: the pod count is the only input; everything else is
//! derived from it (see the "sizing" section of definitions.txt).

use std::fmt;

/// Ports on every device.
pub const PORTS: u32 = 32;
/// Leaf routers in a pod.
pub const LEAVES_PER_POD: u32 = 16;
/// Spine routers in a pod.
pub const SPINES_PER_POD: u32 = 16;
/// Routers in a plane.
pub const ROUTERS_PER_PLANE: u32 = 16;
/// Smallest and largest supported pod counts.
pub const MIN_PODS: u32 = 2;
pub const MAX_PODS: u32 = 32;

/// Derived size of a topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizing {
    pub pods: u32,
    pub planes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SizingError {
    PodsOutOfRange(u32),
}

impl fmt::Display for SizingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SizingError::PodsOutOfRange(p) => write!(
                f,
                "pod count {p} is out of range; must be {MIN_PODS}-{MAX_PODS}"
            ),
        }
    }
}

impl std::error::Error for SizingError {}

impl Sizing {
    /// Size a topology from the pod count, using the minimum number of planes:
    /// the smallest power of two >= pods / 2.
    pub fn from_pods(pods: u32) -> Result<Self, SizingError> {
        if !(MIN_PODS..=MAX_PODS).contains(&pods) {
            return Err(SizingError::PodsOutOfRange(pods));
        }
        let planes = pods.div_ceil(2).next_power_of_two();
        Ok(Sizing { pods, planes })
    }

    /// Spines from each pod in each plane (s = 16 / planes).
    pub fn spines_per_plane(&self) -> u32 {
        SPINES_PER_POD / self.planes
    }

    /// Ports in use on each plane router (one per spine attached to it).
    pub fn plane_ports_used(&self) -> u32 {
        self.pods * self.spines_per_plane()
    }

    pub fn leaves(&self) -> u32 {
        self.pods * LEAVES_PER_POD
    }

    pub fn spines(&self) -> u32 {
        self.pods * SPINES_PER_POD
    }

    pub fn plane_routers(&self) -> u32 {
        self.planes * ROUTERS_PER_PLANE
    }

    /// Total routers: 32 x pods + 16 x planes.
    pub fn total_routers(&self) -> u32 {
        self.leaves() + self.spines() + self.plane_routers()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_out_of_range() {
        for p in [0, 1, 33, 64] {
            assert_eq!(Sizing::from_pods(p), Err(SizingError::PodsOutOfRange(p)));
        }
    }

    /// The table in definitions.txt: pods -> planes.
    #[test]
    fn planes_match_definitions_table() {
        let expect = |range: std::ops::RangeInclusive<u32>, planes: u32| {
            for p in range {
                assert_eq!(Sizing::from_pods(p).unwrap().planes, planes, "pods={p}");
            }
        };
        expect(2..=2, 1);
        expect(3..=4, 2);
        expect(5..=8, 4);
        expect(9..=16, 8);
        expect(17..=32, 16);
    }

    #[test]
    fn total_routers_match_definitions_table() {
        let t = |p| Sizing::from_pods(p).unwrap().total_routers();
        assert_eq!(t(2), 80);
        assert_eq!((t(3), t(4)), (128, 160));
        assert_eq!((t(5), t(8)), (224, 320));
        assert_eq!((t(9), t(16)), (416, 640));
        assert_eq!((t(17), t(32)), (800, 1280));
    }

    /// The user's sizes from the worklog sizing model.
    #[test]
    fn worklog_size_list() {
        for (total, pods, planes, used) in [
            (160, 4, 2, 32),
            (256, 6, 4, 24),
            (320, 8, 4, 32),
            (480, 11, 8, 22),
            (640, 16, 8, 32),
            (960, 22, 16, 22),
            (1280, 32, 16, 32),
        ] {
            let s = Sizing::from_pods(pods).unwrap();
            assert_eq!(
                (s.total_routers(), s.planes, s.plane_ports_used()),
                (total, planes, used),
                "pods={pods}"
            );
        }
    }

    /// Invariants that must hold at every size.
    #[test]
    fn invariants_all_sizes() {
        for p in MIN_PODS..=MAX_PODS {
            let s = Sizing::from_pods(p).unwrap();
            assert!(s.planes.is_power_of_two());
            // spines split evenly across planes
            assert_eq!(s.spines_per_plane() * s.planes, SPINES_PER_POD);
            // plane routers never run out of ports
            assert!(s.plane_ports_used() <= PORTS, "pods={p}");
            // minimum: one fewer plane would not fit (except at 1 plane)
            if s.planes > 1 {
                let fewer = s.planes / 2;
                assert!(p * (SPINES_PER_POD / fewer) > PORTS, "pods={p}");
            }
            // 1:1 — each pod's plane links equal its workload ports
            let plane_links_per_pod = SPINES_PER_POD * ROUTERS_PER_PLANE;
            assert_eq!(plane_links_per_pod, LEAVES_PER_POD * (PORTS / 2));
        }
    }
}
