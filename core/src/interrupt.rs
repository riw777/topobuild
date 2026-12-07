//! Ctrl-C during `routing apply`: the first one stops after the step in
//! progress (or at once, while waiting for a step to settle or for the
//! user); a second one quits at once.
//!
//! `docker exec` runs in its own process group (see docker.rs), so Ctrl-C
//! in the terminal doesn't kill an frr-reload.py halfway through a router.

use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);
static ASKING: AtomicBool = AtomicBool::new(false);

/// Catch Ctrl-C. Call once, before the first step.
pub fn install() -> anyhow::Result<()> {
    ctrlc::set_handler(|| {
        if ASKING.load(Ordering::SeqCst) || STOP.swap(true, Ordering::SeqCst) {
            eprintln!("\nquitting");
            std::process::exit(130);
        }
        eprintln!(
            "\nstopping after the current step (Ctrl-C again to quit now; the step's routers \
             may then be left half done)"
        );
    })?;
    Ok(())
}

/// Ctrl-C was pressed.
pub fn requested() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// While waiting for the user to answer, Ctrl-C quits at once: nothing is
/// in progress.
pub fn asking(on: bool) {
    ASKING.store(on, Ordering::SeqCst);
}
