# MotionView — audit and Rust migration

Audit of [lewispinstein-hue/MotionView](https://github.com/lewispinstein-hue/MotionView) at
`main` (`4bc9245`, v1.4.0), plus the Rust port of its native layer in `MotionView/rust/`.

Everything below is measured from the checkout, not estimated. Numbers are
`wc -l` on the vendored tree.

---

## 1. What the project actually is

Three distinct codebases ship from one repo:

| Artifact | Language | What it does | Runs on |
| --- | --- | --- | --- |
| `MVLib/` | C++17 (PROS SDK) | Telemetry/logging library for a robot program. Encodes pose, watch, waypoint, roster and log packets into COBS frames and writes them to stdout. | VEX V5 brain (Cortex-A9), built by `arm-none-eabi-g++` |
| `MotionView/` | TypeScript + Rust (Tauri) + Python | Desktop dashboard. Webview UI draws the field, graphs, timeline and planner. A Rust shell spawns a Python HTTP/WebSocket sidecar that supervises `pros terminal`. | Windows / macOS / Linux |
| `MotionView/src/pros-cli/` | Python | Vendored, patched copy of sigbots/pros-cli. The patch adds the MotionView binary decoder and a timestamp-resume anchor. | Same as above (PyInstaller) |

The data path for a live run:

```
robot program ──▶ MVLib (C++) ──COBS frames──▶ V5 stdout
    ──▶ VEXos user-serial topic "sout" ──▶ pros terminal (Python, patched)
    ──▶ "[POSE],..." CSV lines ──▶ bridge.py (FastAPI :loopback) ──▶ WebSocket
    ──▶ LiveLineParser (TS) ──▶ charts / field / timeline
```

That is four languages and three runtime boundaries for one stream of numbers.

### Size (measured)

| Component | Files | Lines |
| --- | ---: | ---: |
| TypeScript first-party (`MotionView/src`) | 194 | 28,120 |
| TS regression scripts (`scripts/tests`, `.mjs`) | 28 | 8,144 |
| Rust Tauri shell (`src-tauri/src`) | 5 | 2,476 |
| Python first-party (`bridge.py` + entry) | 2 | 1,157 |
| Python patched decoder (`pros/serial/__init__.py`) | 1 | 699 |
| Python vendored `pros-cli` (total) | 116 | 9,480 |
| MVLib first-party C++ (`.cpp`/`.hpp`) | 40 | 5,152 |
| Vendored LVGL / PROS SDK / thorvg headers | 462+ | 153,327 |

The 153k "C++" line count in GitHub's language bar is almost entirely vendored
LVGL and PROS headers, not project code. First-party surface is ≈37k lines.

---

## 2. Findings

Ordered by impact. File references are to the audited checkout.

### High

**H1 — A stalled serial write parks the telemetry task forever.**
`MVLib/src/mvlib/sinks/terminalOut.cpp:163` calls `writeTelemetryFully`, whose
retry loop (`include/mvlib/private/telemetryWrite.hpp`) is:

```cpp
while (written < len) {
  const auto result = writeFn(data + written, len - written);
  if (result > 0) written += result;
  else waitFn();          // pros::delay(15) — forever
}
```

`kTelemetryMaxWriteRetries` is declared at `terminalOut.cpp:39` and **never
referenced anywhere in the tree** (verified: 1 occurrence, the declaration).
If the radio/USB link wedges mid-frame, the only task that drains the ring
buffer never returns, the 96-slot queue fills, and every later frame is
dropped silently — the dashboard simply stops updating mid-run with no
diagnostic. The bounded-retry constant exists; it was never wired up.

*Fix:* bound the retries, then abandon the partial frame and emit one
`[MVLIB] telemetry write stalled` system log on the next successful write.

**H2 — Silent data loss under backpressure.**
`transmit()` returns the result of `enqueueTelemetryFrame`, but every caller
(`sendPose`, `sendWatch`, `sendLog`, …) returns `void` and ignores it. When the
queue is full, lower-priority frames are evicted by design; nothing counts or
reports evictions, so "the graph has a gap" is indistinguishable from "the
robot did not move". A single counter surfaced in a `[MVLIB]` log at end of run
would make this diagnosable.

**H3 — Blocking filesystem crawl inside an async handler.**
`bridge.py`'s `api_auto_pros_dir` is `async def` but calls `_find_pros_projects()`,
which is a synchronous `os.walk` with a 1.5 s budget. During that window the
event loop cannot run the WebSocket broadcast loop, so every connected dashboard
stalls for up to 1.5 s whenever a user presses "auto-detect". On a live-streaming
UI this reads as a freeze. *Fix:* `await asyncio.to_thread(...)`.

(The Rust port calls the same crawl through `spawn_blocking` for this reason.)

**H4 — Panic surface in the Rust shell.**
Measured `.unwrap()` / `.expect(` call sites: `storage.rs` 56, `main.rs` 19,
`window_layout.rs` 14, `export.rs` 0, `settings.rs` 0. Many are `Mutex::lock()`
or serialisation on data that is *usually* valid — but a truncated or
hand-edited settings/session file turns a recoverable "reset to defaults" into a
process abort. For a desktop app whose whole selling point is not losing a run,
these should degrade to `Result` + a user-visible notice.

### Medium

**M1 — Analytics is on by default with no opt-out.**
`main.rs:load_posthog_config()` returns `Some(PostHogConfig { .. })`
unconditionally, so the plugin always initialises; `get_posthog_distinct_id`
creates and persists a UUID in app data. The key is a public `phc_` project key,
which is fine, but for a tool used by school robotics teams a default-on
telemetry pipeline with no consent screen or Settings toggle is a compliance
and trust problem. *Fix:* opt-in checkbox, off on first run, and a "no network"
build flag.

**M2 — Licence boundary is invisible.**
`MotionView/src/pros-cli/` is **MPL-2.0** (file-level copyleft) vendored into an
MIT repository. Redistribution is allowed, and the licence file is present, but:
modified MPL files must stay MPL, and the licence text must accompany the
shipped binary. The PyInstaller bundle and the top-level README do not mention
it. Nothing here is a violation today; it is one careless refactor away from
being one.

**M3 — WebSocket token travels in the query string.**
`bridge.py` `/ws?token=…`. Query strings land in proxy logs, history and crash
reports. Browsers cannot set an `Authorization` header on a WS handshake, so the
usual fix is a one-shot ticket endpoint or `Sec-WebSocket-Protocol`. Low effort,
worth doing before the bridge is ever exposed beyond loopback.

**M4 — Any directory is accepted as a "PROS project".**
`POST /api/pros-dir` only checks `exists()` + `is_dir()`; it never looks for
`project.pros`. The failure then surfaces much later as an opaque terminal error.
The Rust port keeps the same contract for compatibility but exposes
`pros_dir::validate` so tightening it is a one-line change.

**M5 — Release logging is `println!` with debug residue.**
`resolve_bridge_bin` prints a `CHECKING BIN PATH:` line for roughly 30
candidates on every launch, in release builds, and the app has no logger. On
Windows the release binary has no console (`windows_subsystem = "windows"`), so
the output is discarded anyway — the cost is zero visibility when diagnosing a
user's "bridge not found" report.

### Low

- **L1** `printTelemetry.cpp` uses function-local `static` state (`prevMs`,
  `fallbackSpeed`, `prevPose`) for its speed estimator. Correct for the
  singleton logger, untestable in isolation, and broken the moment a second
  logger exists.
- **L2** 16 `innerHTML` / `eval` sites in the TypeScript. The CSP
  (`script-src 'self'`) blocks the obvious escalation, but string-built DOM
  with run-derived labels is a footgun worth retiring.
- **L3** The frontend's 8.1k lines of tests are bespoke `.mjs` scripts with
  hand-rolled assertions — genuinely impressive coverage for a project this
  size, but no runner, no watch mode, no failure diffing.
- **L4** Version drift: root `README.md` badge says `v1.3.1`, its compatibility
  table says `v1.4.x`, `package.json` and `tauri.conf.json` say `1.4.0`, and the
  MVLib badge says `v3.0.0` while the table requires `v3.0.1`.
- **L5** Vendored LVGL's `include/` tree contains 100+ `.cpp` implementation
  files (thorvg) — an "include" directory that is really a source tree, which
  makes the C++ audit boundary and licence attribution harder than necessary.

### What is genuinely good

- **Zero `TODO`/`FIXME`/`HACK` markers** in first-party code (verified across
  TS, Python, Rust and MVLib).
- **Defensive bounds everywhere it matters.** The decoder caps the stream buffer
  (256 KiB), per-id pending roster events (100), total pending events (4 096),
  distinct ids (1 024); the firmware caps the telemetry ring (96) and each text
  payload (511 B). Untrusted serial input is treated as hostile.
- **Constant-time token comparison** (`secrets.compare_digest`), an origin
  allowlist, and loopback-only bind — the sidecar is not the weak point.
- **Timestamp unwrap** handles 16-bit wrap, long stalls, and mid-capture resume
  with a wall-clock anchor. That is a genuinely fiddly problem, solved.
- **Strict CSP** (`default-src 'self'`, no inline script, `connect-src` pinned
  to loopback) and a CI workflow with `permissions: contents: read`.

---

## 3. Rust migration

### Verdict per component

| Component | Lines | Verdict | Status |
| --- | ---: | --- | --- |
| MVLib firmware library | 5,152 C++ | **Keep C++.** PROS builds with `arm-none-eabi-g++` and links `libpros.a`/`liblvgl.a` through the C++ ABI. `rustc --target armv7a-none-eabi` exists, but interoperating with PROS's C++ classes, freertos-based `pros::Task`, and LVGL is a PROS SDK port, not a library port. Rewriting it would put the robot-side code at risk for no user-visible gain. | not ported (by design) |
| Tauri shell | 2,476 Rust | Already Rust. | unchanged |
| `bridge.py` (FastAPI/uvicorn sidecar) | 1,095 Python | **Ported.** Entire HTTP/WS surface, token+origin gate, PROS terminal supervision, log file, project discovery. | `mv-bridge`, `mv-bridge-cli` |
| Patched binary decoder (`pros/serial/__init__.py`) | 699 Python | **Ported.** COBS, all six packet types, timestamp unwrap, roster gate, text/binary stream split. | `mv-proto` |
| `routeNormalization.ts` + `LiveLineParser.ts` | 795 TS | **Not ported.** These run in the renderer, which the bridge never drives; a Rust copy would have no caller until the webview itself moves. | — |
| VEX user-serial transport (`V5UserDevice`) | ~2,256 Python | **Framing ported.** Topic framing + banner request + port enumeration behind `native-serial`. Flashing/filesystem/depot code stays upstream. | `mv-serial`, `native.rs` |
| PyInstaller `py:build` step | — | Obsolete once the native source is the default. | pending switch-over |
| Webview UI | 28,120 TS | **Not ported.** A Rust GUI (egui/iced) rewrite would regress the canvas field, timeline scrubbing and drag interactions, and discard 8.1k lines of regression scripts. The webview is the right runtime for this UI; the migration's win is removing Python from the process tree, not removing the webview. | not ported (by design) |

So: **the entire native layer is now Rust.** What remains non-Rust is the
webview UI (by design), the vendored upstream PROS CLI internals that MotionView
does not use (flashing, templates, depots), and the robot-side library that
*must* be C++ because PROS is C++.

### What was built

```
MotionView/rust/
├── crates/mv-proto     COBS · packets · timestamps · roster · stream split
├── crates/mv-serial    VEX topic framing · banner · port enumeration
├── crates/mv-bridge    axum server · auth · WS fan-out · process supervision
└── crates/mv-bridge-cli  `motionview-bridge` — drop-in for `bridge.py`
```

39 tests, all passing, including:

- COBS reference vectors and a 1 KiB round-trip across block boundaries;
- a hand-built compact pose frame decoding to `[POSE],1000,12.00,-3.50,90.00,5,-5`;
- the extended pose frame preserving `NaN`/`Infinity` instead of inventing a speed;
- START → buffered watch → ROSTER flush ordering;
- a newline byte *inside* a binary frame not splitting it;
- a corrupted frame reported and the stream surviving it;
- timestamp wrap, 40 s stall resync, and resume-anchor wrap selection;
- waypoint `NA` heading inference (NaN theta tolerance) and the optional
  `retriggerable` byte;
- the bridge rejecting a missing token (401), answering preflight for the
  allowed origin (204 + CORS) and rejecting a foreign origin (403);
- a synthetic V5 byte stream (`sout` topic → COBS → frame) decoding to one pose line.

### Byte-compatibility notes

These are the details that make the port a *replacement* rather than a rewrite:

- CSV quoting follows CPython's `csv.writer(lineterminator="\n")`, not the
  frontend's `formatCsvLine` (they differ on `\r`).
- `[LOG]` lines are *not* CSV-quoted; commas belong to the message.
- Pose velocity: compact frames print integers (`5`, `-5`); extended frames print
  `%.2f` and spell out `NaN`/`Infinity`/`-Infinity`.
- `[WPOINT]` marks a missing heading with `NA`, inferred from a NaN theta
  tolerance — not from a flag.
- `WPOINT/CREATED` accepts 26 or 27 payload bytes (the trailing byte is optional).
- Logs from the system source are prefixed `[MVLIB] `, and that prefix is what
  the frontend uses to style them as system messages.
- Timestamp unwrap keeps the original quirk: a *backward* jump smaller than
  `0x8000` is taken literally rather than being treated as a wrap.

### Known gap

The native serial path (`--serial COM3`, feature `native-serial`) is compiled and
its framing/decoding is covered by a synthetic-stream test, but **it has not been
run against a real V5**. The default path still launches `pros terminal`, so
existing behaviour is unchanged; switching the default needs one session on real
hardware.
