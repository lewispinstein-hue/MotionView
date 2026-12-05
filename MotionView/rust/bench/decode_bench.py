"""Run the legacy Python decoder over the same fixture the Rust bench uses.

    python decode_bench.py <fixture> [chunk_bytes] [repeats]
"""

import importlib.util
import os
import statistics
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
DECODER = os.path.join(
    HERE, "..", "..", "src", "pros-cli", "pros", "serial", "__init__.py"
)


def load_decoder():
    spec = importlib.util.spec_from_file_location("mv_python_decoder", DECODER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def main():
    fixture = sys.argv[1]
    chunk = int(sys.argv[2]) if len(sys.argv) > 2 else 65536
    repeats = int(sys.argv[3]) if len(sys.argv) > 3 else 5

    data = open(fixture, "rb").read()
    decoder = load_decoder()
    reset = getattr(decoder, "_reset_decoder_state", None)

    decoder.decode_bytes_to_str(data[:chunk])

    runs = []
    emitted = 0
    for _ in range(repeats):
        if reset:
            reset()
        started = time.perf_counter()
        emitted = 0
        for offset in range(0, len(data), chunk):
            emitted += len(decoder.decode_bytes_to_str(data[offset : offset + chunk]))
        runs.append(time.perf_counter() - started)

    elapsed = statistics.median(runs)
    print(
        "bytes=%d bytes_per_s=%.0f mb_per_s=%.2f elapsed_ms=%.2f output_bytes=%d"
        % (
            len(data),
            len(data) / elapsed,
            len(data) / elapsed / 1_048_576.0,
            elapsed * 1000.0,
            emitted,
        )
    )


if __name__ == "__main__":
    main()
