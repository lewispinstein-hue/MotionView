# MotionView native layer (Rust)

This workspace replaces MotionView's Python native layer:

| Was | Now |
| --- | --- |
| `src/bridge.py` — FastAPI + uvicorn sidecar | `crates/mv-bridge` + `crates/mv-bridge-cli` |
| `pros/serial/__init__.py` decoder (699 lines) | `crates/mv-proto` |
| `V5UserDevice` topic framing | `crates/mv-serial` + `mv-bridge::native` |

The webview UI and `MVLib` (C++) are intentionally untouched — see
[`../../AUDIT.md`](../../AUDIT.md) §3 for why.

## Crates

| Crate | Responsibility |
| --- | --- |
| `mv-proto` | COBS framing, header byte, all six packet types, 16-bit timestamp unwrap, roster gate, text/binary stream splitting, CSV rendering. No dependencies. |
| `mv-serial` | VEX user-serial topic framing (`sout`/`serr`/`kdbg`), banner request, bounded record buffer. |
| `mv-bridge` | Token + origin gated loopback HTTP/WebSocket, telemetry fan-out, PROS terminal supervision, log file, PROS project discovery, optional native serial source. |
| `mv-bridge-cli` | `motionview-bridge`, a drop-in for `bridge.py` with the same flags. |

## Build and test

```bash
cd MotionView/rust
cargo test --workspace      # 39 tests
cargo build --release
```

The binary lands at `target/release/motionview-bridge` (`.exe` on Windows).

Optional native serial support (opens the V5 port directly instead of launching
`pros terminal`):

```bash
cargo build --release --features mv-bridge/native-serial
```

> Windows note: the default MSVC toolchain needs Visual Studio Build Tools.
> If you are on the `x86_64-pc-windows-gnu` toolchain you also need MinGW; this
> repo was verified with a portable LLVM-MinGW on `PATH` plus
> `RUSTFLAGS="-C link-self-contained=yes -C linker=rust-lld"`.

## Run it standalone

Same contract as `bridge.py`:

```bash
motionview-bridge \
  --host 127.0.0.1 --port 18765 \
  --token "$(uuidgen)" \
  --allowed-origin tauri://localhost \
  --allowed-origin http://tauri.localhost
```

Endpoints: `GET /api/status`, `/api/pros-dir`, `/api/pros-dir/auto`;
`POST /api/start`, `/api/stop`, `/api/kill`, `/api/log`, `/api/pros-dir`;
`GET /ws?token=…`.

Every request needs `x-motionview-token`. `OPTIONS` from a non-allowlisted origin
returns 403; from an allowlisted one it returns 204 with CORS headers.

Native serial instead of `pros terminal`:

```bash
motionview-bridge --token t --allowed-origin tauri://localhost --serial COM3:115200
```

## Switching the desktop app over

**No code change needed for a trial.** The Tauri shell already honours
`MOTIONVIEW_BRIDGE_BIN`:

```bash
# macOS / Linux
MOTIONVIEW_BRIDGE_BIN="$PWD/rust/target/release/motionview-bridge" pnpm dev
```

```powershell
# Windows (PowerShell)
$env:MOTIONVIEW_BRIDGE_BIN = "C:\path\to\MotionView\MotionView\rust\target\release\motionview-bridge.exe"
pnpm dev
```

The shell passes `--host`, `--port`, `--token` and `--allowed-origin` and exports
`MOTIONVIEW_LOG_PATH` / `MOTIONVIEW_BUNDLE_ROOTS`, all of which the Rust binary
accepts. The bridge is then a native child process with no Python runtime.

**To make it permanent** (and delete the PyInstaller path):

1. `src-tauri/src/main.rs` — in `resolve_bridge_bin`, put `motionview-bridge`
   (and `motionview-bridge-<triple>`) ahead of `motionview-py` in `names`.
2. `src-tauri/tauri.conf.json` — replace the `../src/bridge.py` and
   `../src-tauri/bin/motionview-bridge/` resources with the release binary.
3. `package.json` — drop `py:clean` / `py:build` from `dev` and `build`, and
   build the crate instead (`cargo build --release --manifest-path rust/Cargo.toml -p mv-bridge-cli`).
4. Delete `src/bridge.py`, `scripts/build_py.js`, `scripts/clean_py.js` and
   `requirements.txt` once the packaged app runs a full session.

## Compatibility notes

The port matches the behaviour it replaces, including the awkward parts:

- CSV quoting follows CPython's `csv.writer`, and `[LOG]` is not CSV-quoted.
- Compact poses print integer velocities; extended poses print `%.2f` and keep
  `NaN`/`Infinity`.
- `[WPOINT]` writes `NA` for a missing heading, inferred from a NaN theta
  tolerance.
- `WPOINT/CREATED` accepts 26- or 27-byte payloads.
- Timestamp unwrap resolves a wrap at `0x8000` backwards motion, resynchronises
  after a 30 s stall, and honours `MOTIONVIEW_TIMESTAMP_ANCHOR` on resume.

## Known limitation

The native serial backend has not been exercised against physical V5 hardware.
Its framing and decoding are covered by a synthetic `sout`-topic stream test, but
the default remains the `pros terminal` subprocess until someone runs a session
on a real brain.
