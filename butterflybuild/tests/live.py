#!/usr/bin/env python3
"""Live check of routing sets on a deployed lab. Not run by `cargo test`.

Creates a lab from a starter, deploys it, then for each routing set:
  1. `butterflybuild routing apply` in steps, waiting for each to settle (must
     succeed on every router);
  2. once apply says the lab has settled, checks (once) that every leaf
     has a route to every other router's IPv6 loopback (true for every
     set: leaves are never in a shared AS), reporting how many loopbacks
     the other routers have (fewer is expected in shared-AS eBGP sets);
  3. if the set advertises the leaves' workload blocks (an overlay), checks
     that every leaf has a BGP route to every other leaf's block;
  4. applies the same set again, all at once (frr-reload.py must find
     nothing to change) and in steps (every router skipped as done).
The lab is destroyed at the end, even if a step fails (unless --keep).

Needs Docker, containerlab and a built butterflybuild (cargo build). Uses its
own address block and management subnet, so other deployed labs are not
in the way (unless one of them uses the same ones).

    python3 -I tests/live.py                    # every set in the baseline starter, 2 pods
    python3 -I tests/live.py --sets isis ebgp-3-leaf-filter --pods 3 --keep
    python3 -I tests/live.py --sets isis+ebgp-overlay-spines   # stacked

A set whose set.yaml has `stacks_on` is tested on top of the first set
listed there (e.g. isis+ebgp-overlay-spines).
"""

import argparse
import ipaddress
import json
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
LAB = "tblive"
IPV6_PREFIX = "3fff:f00::/24"
MGMT_IPV4 = "10.96.0.0/16"


def run(cmd, check=True):
    """Run a command, echoing it; return its output (stdout + stderr)."""
    cmd = [str(c) for c in cmd]
    print("$ " + " ".join(cmd), flush=True)
    p = subprocess.run(cmd, capture_output=True, text=True)
    out = p.stdout + p.stderr
    if check and p.returncode != 0:
        raise RuntimeError(f"{cmd[0]} {cmd[1]} failed ({p.returncode}):\n{out}")
    return p.returncode, out


def loopback_routes(container):
    """Routed (not connected/local) IPv6 /128 routes on a router."""
    p = subprocess.run(["docker", "exec", container, "vtysh", "-c", "show ipv6 route json"],
                       capture_output=True, text=True)
    try:
        routes = json.loads(p.stdout)
    except json.JSONDecodeError:
        return None
    return {k for k, v in routes.items()
            if k.endswith("/128") and v[0].get("protocol") not in ("connected", "local")}


def check_reached(routers):
    """Once, right after `routing apply` says the lab has settled: every
    leaf must have every other router's loopback. Returns {router: count}
    or raises."""
    want = len(routers) - 1
    with ThreadPoolExecutor(16) as pool:
        got = pool.map(lambda r: loopback_routes(r["container"]), routers)
        counts = {r["name"]: (len(g) if g is not None else -1) for r, g in zip(routers, got)}
    short = [n for n, c in counts.items() if n.startswith("le") and c != want]
    if short:
        raise RuntimeError(f"settled, but {len(short)} leaves are short of {want} loopbacks: "
                           f"{short[:5]} (e.g. {counts[short[0]]})")
    return counts


def bgp_prefixes(container):
    """IPv6 prefixes a router has from BGP, normalized."""
    p = subprocess.run(["docker", "exec", container, "vtysh", "-c", "show ipv6 route bgp json"],
                       capture_output=True, text=True)
    try:
        return {ipaddress.ip_network(k) for k in json.loads(p.stdout)}
    except (json.JSONDecodeError, ValueError):
        return None


def check_workloads(routers):
    """Every leaf must have a BGP route to every other leaf's workload
    block. Returns the number of blocks each leaf must have."""
    leaves = [r for r in routers if r.get("workload_prefix")]
    blocks = {r["name"]: ipaddress.ip_network(r["workload_prefix"]) for r in leaves}
    with ThreadPoolExecutor(16) as pool:
        got = list(pool.map(lambda r: bgp_prefixes(r["container"]), leaves))
    short = []
    for r, g in zip(leaves, got):
        want = {b for n, b in blocks.items() if n != r["name"]}
        if g is None or not want <= g:
            short.append((r["name"], len(want - (g or set()))))
    if short:
        raise RuntimeError(f"{len(short)} leaves are missing other leaves' workload blocks "
                           f"in BGP: {short[:5]} (name, missing)")
    return len(blocks) - 1


def advertises_workloads(lab, routers):
    """The routing just applied advertises the leaves' workload blocks:
    the first leaf's rendered config has a `network` line for its block."""
    leaf = next(r for r in routers if r.get("workload_prefix"))
    block = ipaddress.ip_network(leaf["workload_prefix"])
    text = (lab / "build/routing" / f"{leaf['name']}.conf").read_text()
    return f"network {block}" in text


def ping_loopbacks(routers, family):
    """First leaf pings the last leaf's loopback, from its own loopback:
    traffic has to be forwarded across the fabric, not just routed."""
    leaves = [r for r in routers if r["role"] == "leaf"]
    a, b = leaves[0], leaves[-1]
    src, dst = (a[f"loopback_{family}"], b[f"loopback_{family}"])
    p = subprocess.run(["docker", "exec", a["container"], "ping", "-c", "2", "-W", "2", "-I", src, dst],
                       capture_output=True, text=True)
    if p.returncode != 0:
        raise RuntimeError(f"{a['name']} can't ping {b['name']} {dst} from {src}:\n{p.stdout}{p.stderr}")
    return f"{a['name']}->{b['name']}"


def default_sets(lab):
    """Every set in the lab; one with `stacks_on` goes on top of the first
    set listed there."""
    out = []
    for d in sorted(p for p in (lab / "routing").iterdir() if p.is_dir()):
        m = re.search(r"(?m)^stacks_on:\s*\[\s*([\w-]+)", (d / "set.yaml").read_text())
        out.append(f"{m.group(1)}+{d.name}" if m else d.name)
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pods", type=int, default=2)
    ap.add_argument("--starter", default="baseline")
    ap.add_argument("--sets", nargs="*", help="routing sets to test (default: all in the starter)")
    ap.add_argument("--timeout", type=int, default=600, help="routing apply --settle-timeout")
    ap.add_argument("--keep", action="store_true", help="leave the lab deployed and its folder in place")
    ap.add_argument("--bin", default=str(REPO / "target/debug/butterflybuild"))
    args = ap.parse_args()

    tb = args.bin
    if not Path(tb).is_file():
        sys.exit(f"{tb} not found; run `cargo build` first")

    work = Path(tempfile.mkdtemp(prefix="butterflybuild-live-"))
    lab = work / LAB
    results = []
    deployed = False
    try:
        run([tb, "new", lab, "--from", args.starter])
        settings = lab / "lab.yaml"
        text = settings.read_text()
        text = re.sub(r"(?m)^ipv6_prefix: .*$", f"ipv6_prefix: {IPV6_PREFIX}", text)
        text = re.sub(r"(?m)^mgmt_ipv4: .*$", f"mgmt_ipv4: {MGMT_IPV4}", text)
        settings.write_text(text)
        run([tb, "build", lab, "--pods", args.pods])
        deployed = True
        _, out = run([tb, "deploy", lab])
        print(next((l for l in out.splitlines() if l.startswith("links:")), "deployed"))

        routers = json.loads((lab / "build/routers.json").read_text())["routers"]
        sets = args.sets or default_sets(lab)
        for s in sets:
            names = s.split("+")
            r = {"set": s, "ok": False}
            results.append(r)
            try:
                t0 = time.monotonic()
                _, out = run([tb, "routing", "apply", lab, *names, "--settle-timeout", args.timeout])
                r["apply_s"] = time.monotonic() - t0
                m = re.search(r"applied to (\d+) of (\d+) routers.*?(\d+) lines added, (\d+) removed", out)
                if not m or m.group(1) != m.group(2):
                    raise RuntimeError(f"apply didn't reach every router:\n{out}")
                r["changes"] = f"+{m.group(3)} -{m.group(4)}"
                counts = check_reached(routers)
                others = [c for n, c in counts.items() if not n.startswith("le")]
                r["others"] = f"{min(others)}-{max(others)}"
                if "IPv4 loopback" in out:
                    if "warning" in out:
                        raise RuntimeError(f"apply reported missing routes:\n{out}")
                    ping_loopbacks(routers, "v4")
                    r["others"] += "; IPv4 loopbacks ok"
                ping_loopbacks(routers, "v6")
                if advertises_workloads(lab, routers):
                    r["others"] += f"; workload blocks {check_workloads(routers)} each"
                # Again, all at once: frr-reload.py must find nothing to change.
                _, out = run([tb, "routing", "apply", lab, *names, "--batches", "all", "--no-wait"])
                if "0 lines added, 0 removed" not in out or "warning" in out:
                    raise RuntimeError(f"applying {s} again changed something:\n{out}")
                # Again, in steps: every router is skipped as already done.
                _, out = run([tb, "routing", "apply", lab, *names])
                if "nothing to do" not in out:
                    raise RuntimeError(f"applying {s} again in steps did something:\n{out}")
                r["ok"] = True
            except RuntimeError as e:
                r["error"] = str(e)
                print(f"FAILED {s}: {e}", file=sys.stderr)
    finally:
        if deployed and not args.keep:
            run([tb, "destroy", lab, "--", "--cleanup"], check=False)
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)
        else:
            print(f"kept: {lab}")

    want = len(routers) - 1 if results else 0
    print(f"\n{args.pods} pods, {len(routers) if results else 0} routers; every leaf must reach all {want} other loopbacks")
    print("apply: in steps, waiting for each to settle (see `routing apply --quiet`)")
    print(f"{'set':<24} {'result':<7} {'apply':>7} {'changes':>13}  other routers' loopbacks")
    for r in results:
        print(f"{r['set']:<24} {'ok' if r['ok'] else 'FAILED':<7} "
              f"{r.get('apply_s', 0):>6.0f}s {r.get('changes', ''):>13}  {r.get('others', '')}")
    sys.exit(0 if results and all(r["ok"] for r in results) else 1)


if __name__ == "__main__":
    main()
