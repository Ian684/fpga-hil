# fpga-hil

Local-first, **zero-dependency** FPGA Hardware-in-the-Loop (HIL) runner, AXI DMA hang fuzzer with minimal counterexample reduction, and Git-linked regression tracker.

- **Single-binary Rust CLI** (`std` only — zero external crates: pure-Rust FIPS 180-4 SHA-256, base64, TOML parser, HTTP/1.1 client, JSON engine, `sta-digest`/`util-budget` PPA parser, and HTML report generator).
- **Zero-dependency Python board daemon** (`agent/fpga_hild.py`) with real base64 file staging, board-side SHA-256 verification, AXI DMA `DMASR` bit decoding, byte-level golden mismatch reporting, Linux XADC temperature reading, `/reset` soft-reset endpoint, `--mock` simulation, and `--fault-mode` injection.
- **Honest verification tracking**: every run records `mode` (`mock` vs `pynq`) and `hw_verified` (`true` **only** when executed and passed on live `pynq` hardware — never stamped in mock mode).

[![CI](https://github.com/Ian684/fpga-hil/actions/workflows/ci.yml/badge.svg)](https://github.com/Ian684/fpga-hil/actions/workflows/ci.yml)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)
![Rust std only](https://img.shields.io/badge/rust-zero%20deps-orange)

## Commands

| Command | Purpose |
| --- | --- |
| `fpga-hil init` | Generate a starter `fpga-hil.toml` project config |
| `fpga-hil pack` | Hash `.bit`, `.hwh`, inputs, and golden vectors into an immutable SHA-256 bundle manifest |
| `fpga-hil run` | Transfer bundle bytes to board daemon, verify SHA-256 on board, execute HIL tests, merge optional `--sta` / `--util` PPA reports, check latency regression, append JSONL history |
| `fpga-hil fuzz-dma` | Probe AXI DMA boundaries (unaligned, 4KB crossing, stalls, TLAST), shrink failing case, and emit a runnable Python repro script |
| `fpga-hil reset` | Trigger soft reset / overlay reload on the board daemon |
| `fpga-hil history` | Inspect recorded HIL runs across Git commits (mode, latency, temp, WNS, LUT) |
| `fpga-hil report` | Render a self-contained dark-mode HTML regression report |

## Quick Start (Offline Mock Board)

```sh
cargo build --release
python3 agent/fpga_hild.py --mock --port 8765
```

In a second terminal:

```sh
./target/release/fpga-hil pack --config examples/fault-v-pynq-z2/fpga-hil.toml
./target/release/fpga-hil run  --config examples/fault-v-pynq-z2/fpga-hil.toml --host 127.0.0.1:8765
./target/release/fpga-hil history --file examples/fault-v-pynq-z2/fpga-hil-history.jsonl
./target/release/fpga-hil report  --file examples/fault-v-pynq-z2/fpga-hil-history.jsonl --out fpga-hil-report.html
```

Optional PPA integration from `fpga-flow`:

```sh
./target/release/fpga-hil run --config fpga-hil.toml --sta sta_report.json --util util_report.json
```

### Demo: AXI DMA 4KB-Crossing Fault & Minimal Repro

```sh
python3 agent/fpga_hild.py --mock --fault-mode cross4k --port 8766
./target/release/fpga-hil fuzz-dma --host 127.0.0.1:8766 --repro-out repro_dma_hang.py
```

`fpga-hil` catches the fault, shrinks `len=256, offset=4032` down to **`len=65, offset=4032`** (1 byte past the 4096 boundary), and writes a standalone runnable `repro_dma_hang.py`.

## Verification Status

- **CLI / protocol / SHA-256 / base64 / PPA parser / DMA fuzzer / reducer / mock daemon**: tested in local & CI test suites (`cargo test`, `python3 -m unittest discover -s agent -v`).
- **Live PYNQ-Z2 hardware execution**: pending on-board run. In live (`pynq`) mode, `agent/fpga_hild.py` stages/verifies `.bit` + `.hwh`, loads `pynq.Overlay`, reads XADC temperature, and fails loudly (`HTTP 501`) until you bind your accelerator-specific DMA hook in `BoardState`.

## Tests

```sh
cargo test
python3 -m unittest discover -s agent -v
```

## License

MIT — see [LICENSE](LICENSE).
