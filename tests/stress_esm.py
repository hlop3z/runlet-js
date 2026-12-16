#!/usr/bin/env python3
"""ES-module overhead harness — per-request latency of three handler shapes.

Runs one normally configured server (deterministic handlers, no egress) and measures a
classic script, an `export default` module, and a module that `import`s a registry module,
quantifying the cost of module compile/eval per request. NOT pass/fail — prints a comparison
and a verdict.

Run it inside the build container (it needs the `runlet` binary):
  docker exec -e RUNLET_BIN=/work/target/debug/runlet runlet_build \
      sh -c "cd /work && python3 tests/stress_esm.py"

Env knobs (optional): RUNLET_BIN, ESM_REQUESTS, ESM_CONCURRENCY, MODULES_DIR.
"""

import concurrent.futures
import json
import os
import subprocess
import time
import urllib.error
import urllib.request

BASE_URL = os.environ.get("RUNLET_URL", "http://127.0.0.1:3000")
RUNLET_BIN = os.environ.get("RUNLET_BIN", "")
ESM_REQUESTS = int(os.environ.get("ESM_REQUESTS", "500"))
ESM_CONCURRENCY = int(os.environ.get("ESM_CONCURRENCY", "8"))
MODULES_DIR = os.environ.get(
    "MODULES_DIR",
    os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "tests", "modules"),
)
TRIVIAL = {"script": "function handler(ctx){ return json(1, null); }"}


# -- HTTP ---------------------------------------------------------------------


def _post_timed(body: dict, timeout: float = 30.0):
    """POST /execute -> (latency_s, http_status, error_code|None)."""
    data = json.dumps(body).encode()
    req = urllib.request.Request(
        f"{BASE_URL}/execute", data=data, headers={"Content-Type": "application/json"}
    )
    start = time.time()
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return time.time() - start, resp.getcode(), _code(json.loads(resp.read()))
    except urllib.error.HTTPError as err:
        try:
            return time.time() - start, err.code, _code(json.loads(err.read()))
        except Exception:
            return time.time() - start, err.code, "NON_JSON"
    except Exception:
        return time.time() - start, 0, "NO_RESPONSE"


def _code(body_json: dict):
    err = body_json.get("error") if isinstance(body_json, dict) else None
    return err.get("code") if isinstance(err, dict) else None


def percentile(sorted_vals, pct: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, int(pct / 100.0 * len(sorted_vals)))
    return sorted_vals[idx]


# -- Server lifecycle ---------------------------------------------------------


def _wait_for_server(up: bool, tries: int = 40) -> bool:
    for _ in range(tries):
        _, status, _ = _post_timed(TRIVIAL, timeout=2)
        if (status != 0) == up:
            return True
        time.sleep(0.25)
    return False


def _runlet_bin() -> str:
    """Resolve the `runlet` binary path (cargo-building it once when RUNLET_BIN is unset)."""
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    if RUNLET_BIN:
        return RUNLET_BIN
    subprocess.run(["cargo", "build", "--quiet", "-p", "runlet"], cwd=repo, check=True)
    exe = ".exe" if os.name == "nt" else ""
    return os.path.join(repo, "target", "debug", "runlet" + exe)


def start_box(box_config: dict) -> list:
    """Start the box with `box_config`. Returns the started processes (stop with `stop_box`)."""
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    run_dir = os.path.join(repo, ".stress-run")
    os.makedirs(run_dir, exist_ok=True)
    with open(os.path.join(run_dir, "config.json"), "w", encoding="utf-8") as fh:
        json.dump(box_config, fh)
    procs = [subprocess.Popen(
        [_runlet_bin()], cwd=run_dir, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )]
    if not _wait_for_server(up=True):
        stop_box(procs)
        raise RuntimeError("server failed to start")
    return procs


def stop_box(procs: list):
    for proc in procs:
        proc.terminate()
    for proc in procs:
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
    _wait_for_server(up=False)


# -- ESM overhead -------------------------------------------------------------

SHAPES = {
    "script (classic)": {"script": "function handler(ctx){ return json(1, null); }"},
    "esm export default": {
        "script": "export default function handler(ctx){ return json(1, null); }"
    },
    "esm + import": {
        "script": "import { quote } from 'acme/pricing';\n"
        "export default function handler(ctx){ return json(quote(1,1), null); }"
    },
}


def _bench_shape(body: dict, n: int, concurrency: int) -> dict:
    lats = []

    def one(_):
        lat, status, code = _post_timed(body, timeout=10)
        return lat if status == 200 and code is None else None

    with concurrent.futures.ThreadPoolExecutor(max_workers=concurrency) as ex:
        for r in ex.map(one, range(n)):
            if r is not None:
                lats.append(r)
    lats.sort()
    return {
        "ok": len(lats),
        "p50": percentile(lats, 50),
        "p99": percentile(lats, 99),
        "mean": sum(lats) / len(lats) if lats else 0,
    }


def esm_experiment() -> dict:
    config = {
        "debug": True,
        "server": {"host": "127.0.0.1", "port": 3000},
        "modules_dir": MODULES_DIR,
        "engine": {},
    }
    print(f"  [ESM] starting (modules_dir={MODULES_DIR}) ...")
    procs = start_box(config)
    out = {}
    try:
        time.sleep(1)
        # Measure sequentially (concurrency 1): isolates per-request eval cost from the
        # server-side scheduling/contention noise that buries it at higher concurrency.
        for name, body in SHAPES.items():
            _bench_shape(body, 50, 1)  # warm up
            out[name] = _bench_shape(body, ESM_REQUESTS, 1)
    finally:
        stop_box(procs)
    return out


def report_esm(out: dict):
    us = lambda v: f"{v * 1e6:.0f}us"
    print("\n" + "=" * 56)
    print(
        f"  ES-module overhead — {ESM_REQUESTS} req/shape, {ESM_CONCURRENCY} concurrent"
    )
    print("=" * 56)
    print(f"  {'shape':<22} {'ok':>6} {'p50':>10} {'p99':>10} {'mean':>10}")
    print("  " + "-" * 52)
    for name, s in out.items():
        print(
            f"  {name:<22} {s['ok']:>6} {us(s['p50']):>10} {us(s['p99']):>10} {us(s['mean']):>10}"
        )
    base = out.get("script (classic)", {}).get("mean", 0)
    print("\n  verdict (mean overhead vs classic script):")
    for name, s in out.items():
        if name == "script (classic)":
            continue
        delta = (s["mean"] - base) * 1e6
        print(f"    {name:<22} +{delta:.0f}us/request")
    print()


# -- Main ---------------------------------------------------------------------


def main():
    if _post_timed(TRIVIAL, timeout=2)[1] != 0:
        print(
            "ERROR: a server is already on :3000 — stop it; this harness manages its own."
        )
        raise SystemExit(1)
    report_esm(esm_experiment())


if __name__ == "__main__":
    main()
