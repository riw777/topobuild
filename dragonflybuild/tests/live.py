#!/usr/bin/env python3
"""Live check of dragonflybuild labs. Not run by `cargo test`.

For each size (two small labs by default), creates a lab from the
baseline starter, deploys it, then for each routing set:
  1. `dragonflybuild routing apply` in steps, waiting for each to settle
     (must succeed on every router);
  2. checks that every router has a route to every other router's IPv6
     loopback, and that the first router pings them all;
  3. takes down the global link between groups 1 and 2: with
     ebgp-minimal (no path crosses two global links) the two groups must
     lose each other's loopbacks and nothing else; with any other set
     (IS-IS) every router must still reach everything, round through a
     third group. Then brings the link back and waits for full reach;
  4. applies the set again, all at once (frr-reload.py must find nothing
     to change) and in steps (every router skipped as done).
Each lab is destroyed before the next, even if a step fails (unless
--keep, which keeps the first lab and stops there).

Needs Docker, containerlab and a built dragonflybuild (cargo build). Uses
its own address block and management subnet, so other deployed labs are
not in the way (unless one of them uses the same ones).

    python3 -I dragonflybuild/tests/live.py                     # every set, both sizes
    python3 -I dragonflybuild/tests/live.py --sizes full --sets isis --keep
"""

import argparse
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
LAB = "dflive"
IPV6_PREFIX = "3fff:d00::/24"
MGMT_IPV4 = "10.94.0.0/16"

# Small labs: routers_per_group, global_per_router, groups
SIZES = {
    "full": (3, 1, 4),       # 12 routers, every global port in use
    "partial": (4, 2, 5),    # 20 routers, the last 4 global ports of each group unused
}
# Set whose paths never cross more than one global link.
MINIMAL = "ebgp-minimal"
# How long a link failure or repair may take to show.
FAILOVER_S = 90


def run(cmd, check=True):
    """Run a command, echoing it; return its output (stdout + stderr)."""
    cmd = [str(c) for c in cmd]
    print("$ " + " ".join(cmd), flush=True)
    p = subprocess.run(cmd, capture_output=True, text=True)
    out = p.stdout + p.stderr
    if check and p.returncode != 0:
        raise RuntimeError(f"{cmd[0]} {cmd[1]} failed ({p.returncode}):\n{out}")
    return out


def vtysh_json(container, command):
    p = subprocess.run(["docker", "exec", container, "vtysh", "-c", command],
                       capture_output=True, text=True)
    try:
        return json.loads(p.stdout)
    except json.JSONDecodeError:
        return None


def loopback_routes(container):
    """Routed (not connected/local) IPv6 /128 routes on a router."""
    routes = vtysh_json(container, "show ipv6 route json")
    if routes is None:
        return None
    return {k for k, v in routes.items()
            if k.endswith("/128") and v[0].get("protocol") not in ("connected", "local")}


def group(r):
    return int(r["labels"]["group"])


def counts(routers):
    with ThreadPoolExecutor(16) as pool:
        got = list(pool.map(lambda r: loopback_routes(r["container"]), routers))
    return {r["name"]: (len(g) if g is not None else -1) for r, g in zip(routers, got)}


def expect(routers, want, timeout=0):
    """Wait up to `timeout` seconds until each router's loopback count is
    want(router); raise if it never is."""
    deadline = time.monotonic() + timeout
    while True:
        c = counts(routers)
        wrong = [r["name"] for r in routers if c[r["name"]] != want(r)]
        if not wrong:
            return
        if time.monotonic() >= deadline:
            first = next(r for r in routers if r["name"] == wrong[0])
            raise RuntimeError(f"{len(wrong)} routers don't have the loopbacks they should: "
                               f"{wrong[:5]} (e.g. {c[wrong[0]]}, expected {want(first)})")
        time.sleep(3)


def ping_loopbacks(routers):
    """The first router pings every other router's loopback, from its own."""
    a = routers[0]
    src = a["loopback_v6"]

    def ping(b):
        p = subprocess.run(["docker", "exec", a["container"], "ping", "-c", "2", "-W", "2",
                            "-I", src, b["loopback_v6"]], capture_output=True, text=True)
        return b["name"] if p.returncode != 0 else None

    with ThreadPoolExecutor(16) as pool:
        bad = [n for n in pool.map(ping, routers[1:]) if n]
    if bad:
        raise RuntimeError(f"{a['name']} can't ping {len(bad)} loopbacks: {bad[:5]}")


def global_link_1_2(routers):
    """The router and interface in group 1 whose global link goes to group 2."""
    for r in routers:
        if group(r) != 1:
            continue
        for i in r["interfaces"]:
            if i["class"] == "global" and i["peer"]["group"] == 2:
                return r, i["name"]
    raise RuntimeError("no global link between groups 1 and 2")


def link_failure(routers, per_group, minimal):
    """Down the 1-2 global link, check who loses what, bring it back."""
    want_all = len(routers) - 1
    r, port = global_link_1_2(routers)
    run(["docker", "exec", r["container"], "ip", "link", "set", port, "down"])
    try:
        if minimal:
            # Groups 1 and 2 lose each other's routers, and nothing else.
            expect(routers, lambda x: want_all - per_group if group(x) in (1, 2) else want_all,
                   FAILOVER_S)
            result = f"groups 1, 2 lost each other ({r['name']} {port} down)"
        else:
            # Give a withdrawal time to happen, then everything must still be there.
            time.sleep(15)
            expect(routers, lambda x: want_all, FAILOVER_S)
            result = f"all still reached ({r['name']} {port} down)"
    finally:
        run(["docker", "exec", r["container"], "ip", "link", "set", port, "up"])
    expect(routers, lambda x: want_all, FAILOVER_S)
    return result


def test_size(cb, work, size, sets, timeout, keep):
    lab = work / f"{LAB}-{size}"
    a, h, g = SIZES[size]
    results = []
    deployed = False
    try:
        run([cb, "new", lab])
        settings = lab / "lab.yaml"
        text = settings.read_text()
        text = re.sub(r"(?m)^ipv6_prefix: .*$", f"ipv6_prefix: {IPV6_PREFIX}", text)
        text = re.sub(r"(?m)^mgmt_ipv4: .*$", f"mgmt_ipv4: {MGMT_IPV4}", text)
        text = re.sub(r"(?m)^routers_per_group: \d+", f"routers_per_group: {a}", text)
        text = re.sub(r"(?m)^global_per_router: \d+", f"global_per_router: {h}", text)
        text = re.sub(r"(?m)^# groups: \d+", f"groups: {g}", text)
        settings.write_text(text)
        out = run([cb, "build", lab])
        if f"{g} groups of {a} routers" not in out:
            raise RuntimeError(f"built the wrong size:\n{out}")
        deployed = True
        run([cb, "deploy", lab])
        inventory = json.loads((lab / "build/routers.json").read_text())
        routers = inventory["routers"]
        for s in sets or sorted(p.name for p in (lab / "routing").iterdir() if p.is_dir()):
            r = {"size": size, "routers": len(routers), "set": s, "ok": False}
            results.append(r)
            try:
                t0 = time.monotonic()
                out = run([cb, "routing", "apply", lab, s, "--settle-timeout", timeout])
                r["apply_s"] = time.monotonic() - t0
                m = re.search(r"applied to (\d+) of (\d+) routers.*?(\d+) lines added, (\d+) removed", out)
                if not m or m.group(1) != m.group(2):
                    raise RuntimeError(f"apply didn't reach every router:\n{out}")
                r["changes"] = f"+{m.group(3)} -{m.group(4)}"
                expect(routers, lambda x: len(routers) - 1)
                ping_loopbacks(routers)
                r["failure"] = link_failure(routers, a, s == MINIMAL)
                out = run([cb, "routing", "apply", lab, s, "--batches", "all", "--no-wait"])
                if "0 lines added, 0 removed" not in out or "warning" in out:
                    raise RuntimeError(f"applying {s} again changed something:\n{out}")
                # Again, in steps: every router is skipped as already done.
                out = run([cb, "routing", "apply", lab, s])
                if "nothing to do" not in out:
                    raise RuntimeError(f"applying {s} again in steps did something:\n{out}")
                r["ok"] = True
            except RuntimeError as e:
                r["error"] = str(e)
                print(f"FAILED {size} {s}: {e}", file=sys.stderr)
    except RuntimeError as e:
        results.append({"size": size, "routers": 0, "set": "-", "ok": False, "error": str(e)})
        print(f"FAILED {size}: {e}", file=sys.stderr)
    finally:
        if deployed and not keep:
            run([cb, "destroy", lab, "--", "--cleanup"], check=False)
        if keep:
            print(f"kept: {lab}")
    return results


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--sizes", nargs="*", default=list(SIZES), choices=list(SIZES))
    ap.add_argument("--sets", nargs="*", help="routing sets to test (default: all in the starter)")
    ap.add_argument("--timeout", type=int, default=600, help="routing apply --settle-timeout")
    ap.add_argument("--keep", action="store_true", help="leave the first lab deployed and stop")
    ap.add_argument("--bin", default=str(REPO / "target/debug/dragonflybuild"))
    args = ap.parse_args()

    cb = args.bin
    if not Path(cb).is_file():
        sys.exit(f"{cb} not found; run `cargo build` first")

    work = Path(tempfile.mkdtemp(prefix="dragonflybuild-live-"))
    results = []
    try:
        for s in args.sizes:
            results += test_size(cb, work, s, args.sets, args.timeout, args.keep)
            if args.keep:
                break
    finally:
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)

    print("\nevery router must reach every other router's loopback")
    print(f"{'size':<8} {'routers':>7} {'set':<14} {'result':<7} {'apply':>7} {'changes':>11}  global link 1-2 down")
    for r in results:
        print(f"{r['size']:<8} {r['routers']:>7} {r['set']:<14} {'ok' if r['ok'] else 'FAILED':<7} "
              f"{r.get('apply_s', 0):>6.0f}s {r.get('changes', ''):>11}  {r.get('failure', r.get('error', '')[:60])}")
    sys.exit(0 if results and all(r["ok"] for r in results) else 1)


if __name__ == "__main__":
    main()
