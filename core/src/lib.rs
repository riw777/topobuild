//! topocore: what the topology tools share (butterflybuild builds butterflies
//! with it, railbuild rail fabrics). A tool decides a topology's shape (fabric::Topology and its
//! plan) and gets the rest: lab folders, rendering, containerlab files,
//! deploy, routing apply, checks, and the command line (cli). See
//! docs/design/core-interface.md.

pub mod applied;
pub mod apply;
pub mod applylog;
pub mod check;
pub mod clab;
pub mod cli;
pub mod docker;
pub mod fabric;
pub mod host;
pub mod interrupt;
pub mod inventory;
pub mod lab;
pub mod labexec;
pub mod logs;
pub mod plan;
pub mod reach;
pub mod render;
pub mod routegen;
pub mod routing;
pub mod settings;
pub mod settle;
pub mod starters;
pub mod workloads;
