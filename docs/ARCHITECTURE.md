# Architecture & Wire Protocol

`fpga-hil` pairs a zero-dependency Rust CLI (`src/`) with a zero-dependency Python daemon (`agent/fpga_hild.py`) scoped to **PYNQ-Z2** (`xc7z020clg400-1`, 32-bit AXI DMA, XADC) and **PYNQ-ZU** (`xczu5eg-sfvc784-1-e`, 64-bit AXI DMA, AMS/SysMon).

```mermaid
flowchart LR
  CLI["fpga-hil CLI (Rust std)"] -->|"POST /upload (chunked binary)"| Daemon["fpga-hild (Python stdlib)"]
  CLI -->|"POST /deploy, /run, /dma/probe, /reset"| Daemon
  CLI -->|"reads JSON"| Flow["fpga-flow reports (sta-digest / util-budget / pwr-budget / ila-digest)"]
  CLI -->|"appends"| Ledger["fpga-hil-history.jsonl"]
  Ledger --> Bisect["fpga-hil bisect"]
  Ledger --> Dash["fpga-hil report (SVG HTML dashboard)"]
  Daemon --> Adapter["agent/adapters/pynq_dma.py"]
  Daemon --> Sensor["Linux IIO temp (XADC / AMS-SysMon)"]
```

## HTTP Endpoints (`agent/fpga_hild.py`)

When `--token` or `FPGA_HIL_TOKEN` is set, every `POST` endpoint requires `Authorization: Bearer <token>`.

| Method & Path | Payload | Purpose |
| --- | --- | --- |
| `GET /health` | — | Returns board profile, mode (`mock`/`pynq`), auth flag, and die temperature |
| `POST /upload?name=...&offset=...&final=0\|1&sha256=...` | `application/octet-stream` | Streams `.bit`, `.hwh`, input, and golden artifacts in chunks with final SHA-256 verification |
| `POST /deploy` | JSON (`project`, `board`, SHA-256 fields) | Rejects board mismatches (`HTTP 400`) and stages/loads overlay |
| `POST /run` | JSON (`name`, `input_name`, `golden_name`, `repeats`) | Runs test iterations, checks byte-level golden diff, returns latency & temperature |
| `POST /dma/probe` | JSON (`DmaCase`) | Executes boundary probe and returns decoded `DMASR` status bits |
| `POST /reset` | `{}` | Triggers soft reset / overlay reload |

## Decoded AXI DMA `DMASR` Bits

| Bit | Name | Meaning |
| --- | --- | --- |
| `0` | `HALTED` | DMA channel halted |
| `1` | `IDLE` | DMA channel idle |
| `4` | `DMA_INT_ERR` | Internal error |
| `5` | `DMA_SLV_ERR` | AXI slave error |
| `6` | `DMA_DEC_ERR` | AXI decode error |
| `8–10` | `SG_*_ERR` | Scatter-gather engine errors |

## History Schema (`schema_version: "1.0"`)

Each line of `fpga-hil-history.jsonl` is a compact JSON object containing `timestamp_utc`, `git_commit`, `project`, `board`, `mode`, `status`, `bundle_sha256`, `avg_latency_ms`, `max_latency_ms`, `temp_c`, and `ppa` (`wns_ns`, `tns_ns`, `fmax_mhz`, `lut`, `ff`, `bram`, `dsp`, `power_mw`).
