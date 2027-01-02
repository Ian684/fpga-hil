# fpga-hil

Local-first, **zero-dependency** FPGA Hardware-in-the-Loop (HIL) runner, AXI DMA boundary fuzzer with minimal counterexample reduction, and Git-linked regression dashboard for **PYNQ-Z2** and **PYNQ-ZU**.

[![CI](https://github.com/Ian684/fpga-hil/actions/workflows/ci.yml/badge.svg)](https://github.com/Ian684/fpga-hil/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Ian684/fpga-hil)](https://github.com/Ian684/fpga-hil/releases/latest)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)
![Rust std only](https://img.shields.io/badge/rust-zero%20deps-orange)
![Targets: Z2 & ZU](https://img.shields.io/badge/targets-pynq--z2%20%7C%20pynq--zu-38bdf8)

<p align="center">
  <img src="docs/images/demo-terminal.svg" alt="fpga-hil v0.7.0 CLI session (all-faults DMA fuzzing, diff, check, junit)" width="100%">
</p>

<p align="center">
  <img src="docs/images/dashboard-preview.png" alt="fpga-hil interactive Z2 & ZU HTML regression dashboard (mock dataset)" width="100%">
</p>

## Install

Download a pre-built binary (Linux `x86_64`, macOS `arm64`, Windows `x86_64` + `.sha256`) from [GitHub Releases](https://github.com/Ian684/fpga-hil/releases/latest), or build from source:

```sh
cargo build --release
```

## Supported Boards

| Target | Alias | Family / Part | Default Clock | DMA Addr Width | Sensor |
| --- | --- | --- | --- | --- | --- |
| `pynq-z2` | `z2` | Zynq-7000 (`xc7z020clg400-1`) | 50 MHz | 32-bit | XADC |
| `pynq-zu` | `zu` | Zynq UltraScale+ (`xczu5eg-sfvc784-1-e`) | 100 MHz | 64-bit | AMS / SysMon |

## On-Board Verification

Recorded on 2027-01-02. These checks used the available board-specific designs; they are not end-to-end runs of the `fpga-hil` daemon.

| Board | Hardware check | Result |
| --- | --- | --- |
| PYNQ-Z2 (Zynq-7020) | Loaded the existing `Lab_final_bd.bit` CNN design and ran its 10 image vectors against the notebook's expected outputs. | 10/10 output pairs matched. The notebook reported 0.008848 s average using `time.process_time()` (process CPU time, not wall-clock latency). |
| PYNQ-ZU RevB | Loaded the board-matched PYNQ base overlay (`xczu5eg`) and enumerated its three AXI DMA IPs; read their status registers. | Board/overlay bring-up verified. No DMA data transfer or project-specific accelerator test was run. |

The live `fpga-hil` daemon was not running on either board, and the checked-in example `.bit`/`.hwh` files are placeholders; they were not programmed. The live `fpga-hil run` path therefore remains unverified on hardware.

## Highlights

- **Single-binary zero-dependency Rust CLI** (`std` only): FIPS 180-4 SHA-256, chunked binary HTTP uploader, optional Bearer auth (`--token` / `FPGA_HIL_TOKEN`), TOML config parser, JSON engine, PPA importer, bisect engine, and interactive SVG dashboard generator.
- **Zero-dependency Python daemon** (`agent/fpga_hild.py` + `agent/adapters/pynq_dma.py`): chunked `/upload` with SHA-256 verification, 4 KiB transfer splitter, `DMASR` bit decoder, byte-level golden diff, Linux IIO temperature reading (`xadc` / `ams-sysmon`), `/reset`, `systemd` unit, `--mock` mode, and synthetic `--fault-mode cross4k|tlast|cache` injection.
- **Board-aware AXI DMA fuzzer + counterexample shrinker**: shrinks failing transfers to the smallest trigger and emits a standalone runnable Python reproducer (`repro_dma_hang.py`), with optional `ila-digest` correlation (`--ila`).
- **`fpga-flow` PPA integration & `bisect`**: merges `sta-digest` (`WNS`/`TNS`/`Fmax`), `util-budget` (`LUT`/`FF`/`BRAM`/`DSP`), and `pwr-budget` (`mW`) reports into the JSONL ledger, binary-searches the first bad commit, and renders a filterable dark-mode HTML dashboard with inline SVG trend charts.

## Commands

| Command | Purpose |
| --- | --- |
| `fpga-hil init` | Generate a starter `fpga-hil.toml` for `pynq-z2` or `pynq-zu` |
| `fpga-hil doctor` | Preflight check config, artifact hashes, daemon `/health`, board match, and Bearer auth |
| `fpga-hil pack` | Hash `.bit`, `.hwh`, inputs, and golden vectors into an immutable SHA-256 bundle manifest |
| `fpga-hil run` | Chunk-upload artifacts (`--retries`), verify SHA-256, run tests (`--auto-reset`), merge `--sta`/`--util`/`--power`, detect latency regression, append JSONL history |
| `fpga-hil fuzz-dma` | Deterministic + PRNG (`--seed`/`--random`) Z2/ZU AXI DMA fuzzing (`--all-faults` clusters & shrinks every root cause), optional `--ila` digest |
| `fpga-hil sweep` | Burst/length sweep computing latency, throughput (`MB/s`), and Pareto frontier (`text\|json\|csv\|markdown` + `--html` SVG scatter) |
| `fpga-hil diff` | Compare two runs (or Z2 vs ZU) across latency, speedup, energy/run (`mJ`), temp, `WNS`, `LUT`, and power (`text\|json\|markdown`) |
| `fpga-hil check` | Evaluate latest run against CI budget gates (`--min-wns-ns`, `--max-lut`, `--max-energy-mj`, etc.) with GitHub Step Summary Markdown output |
| `fpga-hil bisect` | Binary-search `fpga-hil-history.jsonl` for the first `FAIL`, `WNS < 0`, or latency regression |
| `fpga-hil junit` | Export `fpga-hil-history.jsonl` to standard JUnit XML for CI test summaries |
| `fpga-hil verify` | Validate ledger schema, boards, test counts, hex digests, and timestamps |
| `fpga-hil export` | Export `fpga-hil-history.jsonl` (including `energy_mj`) to CSV or JSON |
| `fpga-hil completions` | Generate shell completions for `bash`, `zsh`, or `powershell` |
| `fpga-hil reset` | Trigger soft reset / overlay reload on `fpga-hild` |
| `fpga-hil history` | Print recorded runs across Git commits |
| `fpga-hil report` | Render a self-contained HTML dashboard with SVG trends and Z2 vs ZU filters |

## Quick Start

```sh
cargo build --release
python3 agent/fpga_hild.py --mock --board pynq-z2 --port 8765
```

In a second terminal:

```sh
./target/release/fpga-hil pack   --config examples/fault-v-pynq-z2/fpga-hil.toml
./target/release/fpga-hil run    --config examples/fault-v-pynq-z2/fpga-hil.toml --host 127.0.0.1:8765
./target/release/fpga-hil bisect --file   examples/fault-v-pynq-z2/fpga-hil-history.jsonl --board pynq-z2
./target/release/fpga-hil report --file   examples/fault-v-pynq-z2/fpga-hil-history.jsonl --out fpga-hil-report.html
```

Swap in `examples/pynq-zu/fpga-hil.toml` with `--board pynq-zu` to exercise the 64-bit ZU profile.

### Demo: AXI DMA Fuzzer & Minimal Counterexample

```sh
python3 agent/fpga_hild.py --mock --board pynq-zu --fault-mode multi --port 8766
./target/release/fpga-hil fuzz-dma --host 127.0.0.1:8766 --board pynq-zu --all-faults --repro-out repro_dma.py
```

`fpga-hil` clusters and minimizes **every distinct fault class** independently (e.g., `CROSS_4K_BOUNDARY`, `MISSING_TLAST`, `CACHE_COHERENCY`) and writes one standalone runnable repro script per root cause.

### CI Gate & Z2-vs-ZU Diff

```sh
./target/release/fpga-hil diff  --file fpga-hil-history.jsonl --base-board z2 --target-board zu --format markdown
./target/release/fpga-hil check --file fpga-hil-history.jsonl --board z2 --min-wns-ns 0.0 --max-lut 1300 --format markdown
./target/release/fpga-hil junit --file fpga-hil-history.jsonl --out junit.xml
```

### Reusable GitHub Action

```yaml
- uses: Ian684/fpga-hil@v0.8.0
  with:
    args: check --file fpga-hil-history.jsonl --board z2 --min-wns-ns 0.0 --max-lut 1300 --format markdown
```

## Documentation & Tests

- [Architecture & wire protocol](docs/ARCHITECTURE.md)
- [History JSON Schema](schemas/history-v1.json)
- [AXI DMA troubleshooting guide (Z2 & ZU)](docs/DMA_TROUBLESHOOTING.md)
- [Changelog](CHANGELOG.md)
- [Systemd unit for `fpga-hild`](agent/systemd/fpga-hild.service)

```sh
cargo test
python3 -m unittest discover -s agent -v
```

## License

MIT — see [LICENSE](LICENSE).
