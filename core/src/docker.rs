//! Running commands in a lab's routers with `docker exec`, many at a time.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

/// Routers worked on at the same time.
pub const PARALLEL: usize = 32;

/// Longest wait for a `show` command (a busy router can be slow to
/// answer, but not this slow).
pub const SHOW_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for an frr-reload.py run.
pub const RELOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// Run `script` with `sh -c` in `container`; return its stdout. Fails if
/// docker or the script exits with an error, or after `timeout` (the
/// docker client is stopped; what it started in the container may go on).
/// docker runs in its own process group, so Ctrl-C in the terminal doesn't
/// stop it halfway (see interrupt.rs).
pub fn exec(container: &str, script: &str, timeout: Duration) -> Result<String> {
    run(container, script, None, timeout)
}

/// As `exec`, with `input` on the script's stdin.
pub fn exec_with_input(
    container: &str,
    script: &str,
    input: &str,
    timeout: Duration,
) -> Result<String> {
    run(container, script, Some(input), timeout)
}

fn run(container: &str, script: &str, input: Option<&str>, timeout: Duration) -> Result<String> {
    let mut cmd = Command::new("docker");
    cmd.arg("exec");
    if input.is_some() {
        cmd.arg("-i");
    }
    cmd.args([container, "sh", "-c", script]);
    let done = collect(cmd, container, input, timeout)?;
    if done.timed_out {
        bail!(
            "docker exec in {container} gave no answer in {} s (router too busy?)",
            timeout.as_secs()
        );
    }
    if done.code != Some(0) {
        bail!(
            "docker exec in {container} failed: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&done.stdout).into_owned())
}

/// What a command run with `exec_args` did.
#[derive(Debug)]
pub struct Exited {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Exit code (docker's own, 125-127, if it couldn't run the command);
    /// None if killed or timed out.
    pub code: Option<i32>,
    /// Stopped after the timeout (the docker client is; what it started in
    /// the container may go on).
    pub timed_out: bool,
}

/// Run `args` (no shell) in `container`, and return what happened, whatever
/// the exit code. Fails only if docker can't be started.
pub fn exec_args(container: &str, args: &[String], timeout: Duration) -> Result<Exited> {
    let mut cmd = Command::new("docker");
    cmd.arg("exec").arg(container).args(args);
    collect(cmd, container, None, timeout)
}

/// Start `cmd` (a docker command) in its own process group and collect its
/// output until it exits or `timeout` passes.
fn collect(
    mut cmd: Command,
    container: &str,
    input: Option<&str>,
    timeout: Duration,
) -> Result<Exited> {
    let mut child = cmd
        .process_group(0)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running docker")?;
    // Read output while waiting, so a full pipe can't stall docker.
    let mut stdout = child.stdout.take().context("docker exec has no stdout")?;
    let mut stderr = child.stderr.take().context("docker exec has no stderr")?;
    let out = thread::spawn(move || {
        let mut b = Vec::new();
        stdout.read_to_end(&mut b).map(|_| b)
    });
    let err = thread::spawn(move || {
        let mut b = Vec::new();
        stderr.read_to_end(&mut b).map(|_| b)
    });
    if let Some(input) = input {
        let mut stdin = child.stdin.take().context("docker exec has no stdin")?;
        stdin
            .write_all(input.as_bytes())
            .with_context(|| format!("sending input to {container}"))?;
    }
    let deadline = Instant::now() + timeout;
    let (code, timed_out) = loop {
        if let Some(status) = child.try_wait().context("waiting for docker")? {
            break (status.code(), false);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break (None, true);
        }
        thread::sleep(Duration::from_millis(20));
    };
    let stdout = out.join().unwrap_or_else(|_| Ok(Vec::new()))?;
    let stderr = err.join().unwrap_or_else(|_| Ok(Vec::new()))?;
    Ok(Exited {
        stdout,
        stderr,
        code,
        timed_out,
    })
}

/// Names of the running containers containerlab created for lab `name`.
pub fn running_containers(name: &str) -> Result<Vec<String>> {
    ps(name, "{{.Names}}")
}

/// (full container id, name) of the lab's running containers.
pub fn running_container_ids(name: &str) -> Result<Vec<(String, String)>> {
    Ok(ps(name, "{{.ID}} {{.Names}}")?
        .iter()
        .filter_map(|l| l.split_once(' '))
        .map(|(id, n)| (id.to_string(), n.to_string()))
        .collect())
}

/// `docker ps` lines for the lab's running containers.
fn ps(name: &str, format: &str) -> Result<Vec<String>> {
    let out = Command::new("docker")
        .args([
            "ps",
            "--no-trunc",
            "--filter",
            &format!("label=containerlab={name}"),
            "--filter",
            "status=running",
            "--format",
            format,
        ])
        .output()
        .context("running docker")?;
    if !out.status.success() {
        bail!(
            "docker ps failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

/// Run `f` for every item, `workers` at a time, keeping input order.
pub fn parallel<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = Mutex::new(0usize);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    thread::scope(|s| {
        for _ in 0..workers.max(1).min(items.len()) {
            s.spawn(|| {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        let i = *n;
                        *n += 1;
                        i
                    };
                    if i >= items.len() {
                        break;
                    }
                    let r = f(&items[i]);
                    results.lock().unwrap()[i] = Some(r);
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.unwrap())
        .collect()
}
