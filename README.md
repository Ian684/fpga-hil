# fpga-hil

Local-first, **zero-dependency** FPGA Hardware-in-the-Loop (HIL) runner, AXI DMA hang fuzzer with minimal counterexample reduction, and Git-linked regression tracker.

- **Single-binary Rust CLI** (`std` only — zero external crates, pure-Rust FIPS 180-4 SHA-256, TOML parser, HTTP/1.1 client, JSON engine, and HTML report generator).
- **Zero-dependency Python board daemon** (`agent/fpga_hild.py`) targeting **PYNQ-Z2** (with `--mock` and `--fault-mode` for offline CI and DMA fault-injection demos).
- **Deterministic `schema_version: "1.0"` JSON** outputs and strict exit codes (`0` PASS, `1` FAIL/regression, `2` config/I/O error).

[![CI](https://github.com/Ian684/fpga-hil/actions/workflows/ci.yml/badge.svg)](https://github.com/Ian684/fpga-hil/actions/workflows/ci.yml)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)
![Rust std only](https://img.shields.io/badge/rust-zero%20deps-orange)

## Commands

| Command | Purpose |
| --- | --- |
| `fpga-hil init` | Generate a starter `fpga-hil.toml` project config |
| `fpga-hil pack` | Hash `.bit`, `.hwh`, inputs, and golden vectors into an immutable SHA-256 bundle manifest |
| `fpga-hil run` | Deploy bundle to board daemon, execute HIL tests, check latency regression, append JSONL history |
| `fpga-hil fuzz-dma` | Run AXI DMA boundary probes (unaligned, 4KB crossing, stalls, TLAST), shrink failing case, and emit a minimal Python repro script |
| `fpga-hil history` | Inspect recorded HIL runs across Git commits |
| `fpga-hil report` | Render a self-contained dark-mode HTML regression report |

## Quick Start (Offline Mock Board)

Build the CLI:

```sh
cargo build --release
```

Start the mock board daemon (in terminal 1):

```sh
python3 agent/fpga_hild.py --mock --port 8765
```

Pack, run, view history, and render the HTML report (in terminal 2):

```sh
./target/release/fpga-hil pack --config examples/fault-v-pynq-z2/fpga-hil.toml
./target/release/fpga-hil run  --config examples/fault-v-pynq-z2/fpga-hil.toml --host 127.0.0.1:8765
./target/release/fpga-hil history --file examples/fault-v-pynq-z2/fpga-hil-history.jsonl
./target/release/fpga-hil report  --file examples/fault-v-pynq-z2/fpga-hil-history.jsonl --out fpga-hil-report.html
```

### Demo: AXI DMA 4KB-Crossing Fault Detection & Counterexample Minimization

Start the daemon with synthetic 4KB-crossing fault injection:

```sh
python3 agent/fpga_hild.py --mock --fault-mode cross4k --port 8766
```

Run the fuzzer:

```sh
./target/release/fpga-hil fuzz-dma --host 127.0.0.1:8766 --repro-out repro_dma_hang.py
```

`fpga-hil` flags the fault, shrinks the failing transfer (clearing unnecessary `reset`, `stall_cycles`, `tlast_gap`, and shrinking `length_bytes` via binary search), and emits a standalone `repro_dma_hang.py` script.

## Status & Scope

- **v0.1.0** provides the full Rust CLI, SHA-256 manifest packer, JSONL regression ledger, HTML report generator, DMA boundary fuzzer + reducer, and the HTTP board daemon (`agent/fpga_hild.py`) with `--mock` and fault-injection modes.
- The live `pynq.Overlay` hardware path in `agent/fpga_hild.py` currently serves as a thin scaffold; board-specific MMIO/DMA register hooks and `openFPGALoader` adapters are planned next.

## Tests

```sh
cargo test
python3 -m unittest discover -s agent -v
```

## License

MIT — see [LICENSE](LICENSE).
