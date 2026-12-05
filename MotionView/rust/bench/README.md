# Bridge benchmarks

Two harnesses compare the Rust bridge (`crates/mv-bridge-cli`) with the Python
bridge it replaces (`src/bridge.py` plus the patched `src/pros-cli` decoder).

Both feed the decoders the *same bytes* and start the servers with the same
flags the Tauri shell uses, so the comparison is like for like.

## Decode throughput

`decode-bench` writes a protocol-valid fixture and times a full decode; the
Python harness runs the legacy decoder over that same file in the same chunk
size.

```bash
cd rust
cargo run -p decode-bench --release -- gen /tmp/telemetry.bin 200000
cargo run -p decode-bench --release -- run /tmp/telemetry.bin 65536 5
python bench/decode_bench.py /tmp/telemetry.bin 65536 5
```

The fixture is 200,000 frames (3,322,088 bytes): 80% compact poses, 9% numeric
watch events, 1% log lines, plus roster and waypoint frames.

## Cold start and idle cost

```bash
python bench/boot.py rust 8
MV_PYTHON=/path/to/python python bench/boot.py py 8
```

Each run uses a fresh TCP port (avoids TIME_WAIT skew), discards two warm-ups,
and measures spawn to first authenticated `200` on `/api/status`. Working set
and CPU come from `Get-Process` after the timing window; sampling is skipped on
non-Windows hosts.

## Results

Windows x86_64, `x86_64-pc-windows-gnu` release build (`lto = "thin"`,
`codegen-units = 1`, `strip = true`), CPython 3.12.7 with FastAPI 0.165 /
uvicorn 0.55 / pydantic 2.14.

Cold starts are medians of six runs; decode figures are medians of eight
recorded runs (each run already reporting the median of five internal repeats):

| Metric | Python bridge | Rust bridge | Ratio |
| --- | --- | --- | --- |
| Cold start | 809 ms (799-840) | 278 ms (272-303) | 2.9x |
| Idle working set | 54.8 MB | 7.4 MB | 7.4x |
| Decode 200,000 frames | 1,117 ms (1,010-1,366) | 289 ms (264-303) | 3.9x |
| Decode throughput | 2.8 MiB/s | 11.0 MiB/s | 3.9x |
| Per-frame decode cost | 5.59 us | 1.44 us | 3.9x |
| Idle CPU | 0.2% or less | 0% | |
| Shipped payload | 61 MB | 1.6 MB | 38x |

Both decoders produced exactly **7,793,137 bytes** of output from the fixture,
so the speed difference is not the result of doing less work.

The Rust process also reaches its listener in 92-99 ms when timed from a shell;
the 278 ms above includes the harness's own process-spawn overhead, which the
Python number carries as well.

## Caveats

- Neither server started a `pros` child, so these numbers isolate the bridge.
  Serial throughput is not covered: it needs a V5 radio.
- The Python figures come from an embeddable interpreter, which starts faster
  than a PyInstaller one-file bundle, so they flatter Python if anything.
- The Tauri application shell is not measured; it cannot be built in this
  environment.
