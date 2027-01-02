# Changelog

## [Unreleased]

### Documentation
- Record the 2027-01-02 PYNQ-Z2 CNN vector test and PYNQ-ZU base-overlay bring-up, including the limits of each check.

## [v0.8.0] — 2026-12-30

### Added
- Deterministic property-based DMA fuzzing (`--seed N --random M`) via built-in `xorshift64*` PRNG, feeding directly into `--all-faults` clustering and delta shrinking.
- `fpga-hil sweep`: burst/length matrix sweep computing latency (`ms`), throughput (`MB/s`), and exact non-dominated **Pareto frontier** (`text|json|csv|markdown` + `--html` inline SVG scatter report).
- `fpga-hil verify`: validates `fpga-hil-history.jsonl` against `schemas/history-v1.json` (schema version, board target, test counts, hex digests, monotonic timestamps).
- `fpga-hil export`: exports ledger rows (including `energy_mj`) to RFC-4180 CSV or JSON.
- Resilient transfers: `--retries N` exponential backoff in chunked uploads and `--auto-reset` recovery on `fpga-hil run`.
- `fpga-hil completions <bash|zsh|powershell>` and `schemas/history-v1.json`.

## [v0.7.0] — 2026-12-30

### Added
- `fpga-hil doctor`: preflight diagnostics checking `fpga-hil.toml`, board target (`pynq-z2`/`pynq-zu`), artifact SHA-256 hashing, daemon `/health`, board match, and Bearer auth status.
- `fpga-hil junit`: standard JUnit XML exporter for GitHub Actions, GitLab CI, and Jenkins (flags both run failures and `WNS < 0` timing violations).
- Reusable GitHub Composite Action (`action.yml`) downloading verified pre-built release binaries and piping output directly into `GITHUB_STEP_SUMMARY`.
- Updated `docs/images/demo-terminal.svg` showcasing `--all-faults` multi-root-cause shrinking, `diff`, `check`, and `junit`.

## [v0.6.0] — 2026-12-30

### Added
- `fpga-hil diff`: compares any two runs (including `pynq-z2` vs `pynq-zu`) across latency, speedup ratio, energy per run (`mJ`), temperature, timing (`WNS`/`Fmax`), resources (`LUT`/`FF`/`BRAM`/`DSP`), and power (`mW`), with `text`, `json`, and `markdown` outputs and `--fail-on-regress`.
- `fpga-hil check`: CI/PR gate engine evaluating budget thresholds (`--max-latency-ms`, `--min-wns-ns`, `--max-lut`, `--max-bram`, `--max-dsp`, `--max-power-mw`, `--max-temp-c`, `--max-energy-mj`) with GitHub Step Summary Markdown output (`--format markdown`).
- Multi-fault discovery (`fpga-hil fuzz-dma --all-faults`): clusters failures by fault signature (`err_decode`), minimizes **every distinct root cause** independently, and writes one runnable repro script per fault class.
- `--fault-mode multi` in `agent/fpga_hild.py` combining `cross4k`, `tlast`, and `cache` faults for end-to-end multi-fault testing.

## [v0.5.1] — 2026-12-30

### Fixed
- Strip leading UTF-8 BOM when reading `fpga-hil-history.jsonl` (PowerShell `Set-Content -Encoding UTF8` compatibility).

### Added
- CLI end-to-end integration test suite (`tests/cli_e2e.rs`).
- Demo terminal SVG (`docs/images/demo-terminal.svg`) and rendered Z2/ZU dashboard screenshot (`docs/images/dashboard-preview.png`).
- AXI DMA troubleshooting guide (`docs/DMA_TROUBLESHOOTING.md`) and `.gitattributes`.

## [v0.5.0] — 2026-12-30

### Added
- Chunked binary artifact upload (`POST /upload`) with final SHA-256 verification on daemon.
- Optional Bearer token authentication (`--token` / `FPGA_HIL_TOKEN`) for lab LAN deployments.
- Reusable AXI DMA adapter (`agent/adapters/pynq_dma.py`) with 4 KiB transfer splitting, `DMASR` bit decoding, and `PynqDmaRunner` wrapper.
- Explicit board profiles and validation restricted to **`pynq-z2`** (Zynq-7020 / 32-bit DMA / XADC) and **`pynq-zu`** (XCZU5EG / 64-bit DMA / AMS-SysMon).
- Expanded DMA boundary fuzzer with `cache_dirty` probe, `--fault-mode cache`, and `--ila` correlation for `ila-digest` reports.
- `fpga-hil bisect` binary-search command over `fpga-hil-history.jsonl` to pinpoint the first `FAIL`, `WNS < 0`, or latency regression.
- Power (`--power` / `mW`) and `TNS` PPA metrics alongside `WNS`, `Fmax`, `LUT`, `FF`, `BRAM`, and `DSP`.
- Self-contained interactive HTML dashboard with inline SVG trend charts, Z2 vs ZU summary cards, and client-side table filters.
- `examples/pynq-zu/` starter config and vectors, `agent/systemd/fpga-hild.service`, `docs/ARCHITECTURE.md`, and cross-platform release workflow (`.github/workflows/release.yml`).

## [v0.2.0] — 2026-12-30
- Base64 artifact transfer, board-side SHA-256 checks, `sta-digest`/`util-budget` PPA integration, `/reset` endpoint, and HTML regression report.

## [v0.1.0] — 2026-12-30
- Initial zero-dependency Rust CLI (`init`, `pack`, `run`, `fuzz-dma`, `history`, `report`), FIPS 180-4 SHA-256, minimal DMA counterexample reducer, and Python mock daemon.
