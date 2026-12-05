"""Measure cold start, idle working set and idle CPU for either bridge.

    python boot.py rust [runs]
    python boot.py py   [runs]

Overrides: MV_RUST_BIN, MV_PYTHON, MV_PY_SCRIPT, MV_TOKEN.
Fresh TCP port per run, two discarded warm-ups, readiness = listener accepts a
connection plus one authenticated GET /api/status.
"""

import json
import os
import socket
import statistics
import subprocess
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
RUST_DIR = os.path.abspath(os.path.join(HERE, ".."))
PROJECT_DIR = os.path.abspath(os.path.join(RUST_DIR, ".."))

DEFAULT_BIN = "motionview-bridge.exe" if sys.platform == "win32" else "motionview-bridge"
RUST_BIN = os.environ.get(
    "MV_RUST_BIN", os.path.join(RUST_DIR, "target", "release", DEFAULT_BIN)
)
PY_BIN = os.environ.get("MV_PYTHON", sys.executable)
PY_SCRIPT = os.environ.get("MV_PY_SCRIPT", os.path.join(PROJECT_DIR, "src", "bridge.py"))

BASE_PORT = 19100
TOKEN = os.environ.get("MV_TOKEN", "bench-token")


def build_command(which, port):
    common = [
        "--host",
        "127.0.0.1",
        "--port",
        str(port),
        "--token",
        TOKEN,
        "--allowed-origin",
        "tauri://localhost",
    ]
    if which == "rust":
        return [RUST_BIN] + common
    return [PY_BIN, PY_SCRIPT] + common


def wait_listening(port, deadline_s=20.0):
    end = time.perf_counter() + deadline_s
    while time.perf_counter() < end:
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.25):
                return True
        except OSError:
            time.sleep(0.001)
    return False


def confirm(port):
    request = urllib.request.Request(
        "http://127.0.0.1:%d/api/status" % port,
        headers={"x-motionview-token": TOKEN},
    )
    try:
        with urllib.request.urlopen(request, timeout=2.0) as response:
            return response.status == 200 and b"running" in response.read()
    except OSError:
        return False


def process_stats(pid):
    if sys.platform != "win32":
        return None, None
    script = (
        "$p = Get-Process -Id %d -ErrorAction SilentlyContinue; "
        "if ($p) { '{0};{1}' -f $p.WorkingSet64, $p.CPU } else { '' }" % pid
    )
    out = subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
        capture_output=True,
        text=True,
    ).stdout.strip()
    if not out:
        return None, None
    working_set, cpu = out.split(";")
    return int(working_set) / 1024.0, float(cpu)


def stop(process):
    if sys.platform == "win32":
        subprocess.run(
            ["taskkill", "/PID", str(process.pid), "/T", "/F"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    else:
        process.terminate()
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        process.kill()


def run_once(which, port):
    started = time.perf_counter()
    process = subprocess.Popen(
        build_command(which, port), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )
    try:
        if not wait_listening(port):
            return None
        boot_ms = (time.perf_counter() - started) * 1000.0
        if not confirm(port):
            return None

        time.sleep(2.0)
        _, cpu_a = process_stats(process.pid)
        time.sleep(5.0)
        rss_kb, cpu_b = process_stats(process.pid)
        idle_cpu = None
        if cpu_a is not None and cpu_b is not None:
            idle_cpu = (cpu_b - cpu_a) / 5.0 * 100.0

        return {"boot_ms": boot_ms, "rss_kb": rss_kb, "idle_cpu_pct": idle_cpu}
    finally:
        stop(process)


def main():
    which = sys.argv[1] if len(sys.argv) > 1 else "rust"
    runs = int(sys.argv[2]) if len(sys.argv) > 2 else 8

    port = BASE_PORT
    for _ in range(2):
        port += 1
        run_once(which, port)

    results = []
    for _ in range(runs):
        port += 1
        outcome = run_once(which, port)
        if outcome is None:
            print(json.dumps({"error": "never became ready", "which": which}))
            return
        results.append(outcome)

    working_sets = [r["rss_kb"] for r in results if r["rss_kb"] is not None]
    cpu_samples = [r["idle_cpu_pct"] for r in results if r["idle_cpu_pct"] is not None]
    summary = {
        "which": which,
        "runs": runs,
        "boot_ms_median": round(statistics.median(r["boot_ms"] for r in results), 1),
        "boot_ms_min": round(min(r["boot_ms"] for r in results), 1),
        "boot_ms_max": round(max(r["boot_ms"] for r in results), 1),
        "boot_ms_all": [round(r["boot_ms"], 1) for r in results],
        "rss_mb_median": round(statistics.median(working_sets) / 1024.0, 1)
        if working_sets
        else None,
        "idle_cpu_pct_median": statistics.median(cpu_samples) if cpu_samples else None,
    }
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
