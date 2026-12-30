#!/usr/bin/env python3
"""fpga-hild: Zero-dependency board daemon for fpga-hil v0.2.0.

Supports:
- PYNQ-Z2 and PYNQ-ZU profiles (`pynq-z2` / `pynq-zu`) with `pynq.Overlay` + Linux IIO temperature read
- Offline `--mock` simulation for CI and local testing
- Optional `--fault-mode cross4k|tlast` injection to test `fpga-hil fuzz-dma`
- Real file staging with board-side SHA-256 verification and `/reset` watchdog
"""

from __future__ import annotations

import argparse
import base64
import glob
import hashlib
import json
import sys
import tempfile
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any


def read_xadc_temp_c(fallback: float = 47.5) -> float:
    """Read Zynq PS/XADC die temperature from Linux IIO sysfs when available."""
    for raw_path in sorted(glob.glob("/sys/bus/iio/devices/iio:device*/in_temp0_raw")):
        try:
            dev_dir = Path(raw_path).parent
            raw = float(Path(raw_path).read_text(encoding="utf-8").strip())
            scale = float((dev_dir / "in_temp0_scale").read_text(encoding="utf-8").strip())
            offset_p = dev_dir / "in_temp0_offset"
            offset = float(offset_p.read_text(encoding="utf-8").strip()) if offset_p.exists() else 0.0
            # IIO formula: (raw + offset) * scale / 1000.0 => degrees C
            return round(((raw + offset) * scale) / 1000.0, 1)
        except (OSError, ValueError):
            continue
    return fallback


def first_mismatch(actual: bytes, golden: bytes) -> dict[str, Any] | None:
    """Return the first differing byte offset or length mismatch."""
    n = min(len(actual), len(golden))
    for i in range(n):
        if actual[i] != golden[i]:
            return {
                "offset": i,
                "expected_hex": f"0x{golden[i]:02x}",
                "actual_hex": f"0x{actual[i]:02x}",
                "actual_len": len(actual),
                "golden_len": len(golden),
            }
    if len(actual) != len(golden):
        return {
            "offset": n,
            "expected_hex": None,
            "actual_hex": None,
            "actual_len": len(actual),
            "golden_len": len(golden),
        }
    return None


def decode_axi_dmasr(val: int) -> list[str]:
    """Decode key Xilinx AXI DMA status register (DMASR) bits."""
    flags = []
    if val & (1 << 0):
        flags.append("HALTED")
    if val & (1 << 1):
        flags.append("IDLE")
    if val & (1 << 4):
        flags.append("DMA_INT_ERR")
    if val & (1 << 5):
        flags.append("DMA_SLV_ERR")
    if val & (1 << 6):
        flags.append("DMA_DEC_ERR")
    return flags


BOARD_PROFILES: dict[str, dict[str, Any]] = {
    "pynq-z2": {
        "family": "zynq-7000",
        "part": "xc7z020clg400-1",
        "default_clock_mhz": 50.0,
        "dma_addr_width": 32,
        "temp_sensor": "xadc",
    },
    "pynq-zu": {
        "family": "zynq-ultrascale+",
        "part": "xczu5eg-sfvc784-1-e",
        "default_clock_mhz": 100.0,
        "dma_addr_width": 64,
        "temp_sensor": "ams-sysmon",
    },
}


def normalize_board(raw: str) -> str:
    key = raw.strip().lower()
    if key in ("z2", "pynq-z2"):
        return "pynq-z2"
    if key in ("zu", "pynq-zu"):
        return "pynq-zu"
    raise ValueError(f"unsupported board '{raw}' (supported: pynq-z2, pynq-zu)")


class BoardState:
    def __init__(self, board: str, mock: bool, fault_mode: str = "none", workdir: Path | None = None) -> None:
        self.board = normalize_board(board)
        self.profile = BOARD_PROFILES[self.board]
        self.mock = mock
        self.fault_mode = fault_mode
        self.workdir = workdir or Path(tempfile.mkdtemp(prefix="fpga-hild-"))
        self.workdir.mkdir(parents=True, exist_ok=True)
        self.deployed: dict[str, Any] | None = None
        self.overlay = None
        self.temp_c = 47.5

    def _verify_and_write(self, name: str, b64_data: str | None, expected_sha: str) -> tuple[Path | None, str | None]:
        if not b64_data:
            return None, None
        try:
            raw = base64.b64decode(b64_data.encode("ascii"), validate=True)
        except ValueError as exc:
            return None, f"invalid base64 for {name}: {exc}"
        actual_sha = hashlib.sha256(raw).hexdigest()
        if actual_sha != expected_sha:
            return None, f"SHA-256 mismatch for {name}: expected {expected_sha[:12]}, got {actual_sha[:12]}"
        dest = self.workdir / name
        dest.write_bytes(raw)
        return dest, None

    def deploy(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        required = ("project", "board", "bitstream_sha256", "hwh_sha256", "bundle_sha256")
        for key in required:
            if not req.get(key):
                return 400, {"ok": False, "error": f"missing required field '{key}'"}

        try:
            req_board = normalize_board(req["board"])
        except ValueError as exc:
            return 400, {"ok": False, "error": str(exc)}

        if req_board != self.board:
            return 400, {"ok": False, "error": f"bundle targets '{req_board}', but daemon is configured for '{self.board}'"}

        bit_path, err = self._verify_and_write("design.bit", req.get("bitstream_b64"), req["bitstream_sha256"])
        if err:
            return 400, {"ok": False, "error": err}
        hwh_path, err = self._verify_and_write("design.hwh", req.get("hwh_b64"), req["hwh_sha256"])
        if err:
            return 400, {"ok": False, "error": err}

        if not self.mock:
            if bit_path is None:
                return 400, {"ok": False, "error": "live pynq mode requires bitstream_b64 payload"}
            try:
                from pynq import Overlay  # type: ignore[import-not-found]
            except ImportError as exc:
                return 503, {"ok": False, "error": f"pynq package not installed on host: {exc}"}
            try:
                self.overlay = Overlay(str(bit_path))
            except Exception as exc:  # noqa: BLE001
                return 500, {"ok": False, "error": f"Overlay load failed: {exc}"}

        self.deployed = {
            "project": req["project"],
            "board": req_board,
            "profile": self.profile,
            "bitstream_sha256": req["bitstream_sha256"],
            "hwh_sha256": req["hwh_sha256"],
            "bundle_sha256": req["bundle_sha256"],
            "clock_mhz": req.get("clock_mhz", self.profile["default_clock_mhz"]),
            "bitstream_staged": str(bit_path) if bit_path else None,
            "hwh_staged": str(hwh_path) if hwh_path else None,
            "deployed_at": time.time(),
        }
        return 200, {"ok": True, "mode": "mock" if self.mock else "pynq", "deployed": self.deployed}

    def run_test(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        if self.deployed is None:
            return 409, {"status": "FAIL", "reason": "no bitstream deployed"}

        in_bytes = int(req.get("input_bytes", 64))
        in_raw = b""
        golden_raw: bytes | None = None

        if req.get("input_b64"):
            try:
                in_raw = base64.b64decode(req["input_b64"].encode("ascii"), validate=True)
            except ValueError as exc:
                return 400, {"status": "FAIL", "reason": f"invalid input_b64: {exc}"}
            if req.get("input_sha256") and hashlib.sha256(in_raw).hexdigest() != req["input_sha256"]:
                return 400, {"status": "FAIL", "reason": "input SHA-256 mismatch"}
            in_bytes = len(in_raw)

        if req.get("golden_b64"):
            try:
                golden_raw = base64.b64decode(req["golden_b64"].encode("ascii"), validate=True)
            except ValueError as exc:
                return 400, {"status": "FAIL", "reason": f"invalid golden_b64: {exc}"}
            if req.get("golden_sha256") and hashlib.sha256(golden_raw).hexdigest() != req["golden_sha256"]:
                return 400, {"status": "FAIL", "reason": "golden SHA-256 mismatch"}

        repeats = max(1, int(req.get("repeats", 1)))
        latencies = []
        actual_out = golden_raw if golden_raw is not None else b""

        for _ in range(repeats):
            t0 = time.perf_counter()
            if self.mock:
                _ = hashlib.sha256(in_raw + self.deployed["bundle_sha256"].encode()).digest()
                time.sleep(0.001 + min(in_bytes, 4096) / 10_000_000)
            else:
                # Hardware DMA hook: requires accelerator-specific MMIO/DMA driver binding
                # on self.overlay. Fail loudly instead of returning fabricated results.
                return 501, {
                    "name": req.get("name", "unnamed"),
                    "status": "FAIL",
                    "reason": "Overlay loaded on PYNQ, but no board-specific DMA runner hook is registered yet. Subclass BoardState.execute_hw() for your accelerator.",
                }
            latencies.append((time.perf_counter() - t0) * 1000.0)

        mismatch = first_mismatch(actual_out, golden_raw) if golden_raw is not None else None
        avg_ms = sum(latencies) / len(latencies)
        max_ms = max(latencies)
        self.temp_c = read_xadc_temp_c(round(47.2 + min(in_bytes, 4096) / 2048.0, 1))

        if mismatch is not None:
            return 500, {
                "name": req.get("name", "unnamed"),
                "status": "FAIL",
                "reason": "golden output mismatch",
                "mismatch": mismatch,
                "repeats": repeats,
                "avg_latency_ms": round(avg_ms, 3),
                "max_latency_ms": round(max_ms, 3),
                "temp_c": self.temp_c,
                "bundle_sha256": self.deployed["bundle_sha256"],
            }

        return 200, {
            "name": req.get("name", "unnamed"),
            "status": "PASS",
            "mode": "mock" if self.mock else "pynq",
            "repeats": repeats,
            "avg_latency_ms": round(avg_ms, 3),
            "max_latency_ms": round(max_ms, 3),
            "temp_c": self.temp_c,
            "bundle_sha256": self.deployed["bundle_sha256"],
        }

    def reset(self) -> tuple[int, dict[str, Any]]:
        if not self.mock and self.deployed and self.deployed.get("bitstream_staged"):
            try:
                from pynq import Overlay  # type: ignore[import-not-found]
                self.overlay = Overlay(self.deployed["bitstream_staged"])
            except Exception as exc:  # noqa: BLE001
                return 500, {"ok": False, "error": f"soft reset reload failed: {exc}"}
        return 200, {"ok": True, "mode": "mock" if self.mock else "pynq", "reset_at": time.time()}

    def dma_probe(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        length = int(req.get("length_bytes", 0))
        offset = int(req.get("offset_bytes", 0))
        tlast_gap = int(req.get("tlast_gap", 0))
        crosses_4k = length > 0 and (offset // 4096) != ((offset + length - 1) // 4096)

        if self.fault_mode == "cross4k" and crosses_4k:
            s2mm = 0x00000001
            mm2s = 0x00001002
            return 500, {
                "ok": False,
                "reason": "AXI DMA S2MM hang: transfer crosses 4KB boundary without split",
                "dma_status": {
                    "s2mm_dmasr": f"0x{s2mm:08x}",
                    "s2mm_flags": decode_axi_dmasr(s2mm),
                    "mm2s_dmasr": f"0x{mm2s:08x}",
                    "mm2s_flags": decode_axi_dmasr(mm2s),
                    "err_decode": "CROSS_4K_BOUNDARY",
                    "length_bytes": length,
                    "offset_bytes": offset,
                },
            }

        if self.fault_mode == "tlast" and tlast_gap > 0:
            s2mm = 0x00000001
            mm2s = 0x00000000
            return 500, {
                "ok": False,
                "reason": f"AXI4-Stream TLAST missing/delayed by {tlast_gap} cycles",
                "dma_status": {
                    "s2mm_dmasr": f"0x{s2mm:08x}",
                    "s2mm_flags": decode_axi_dmasr(s2mm),
                    "mm2s_dmasr": f"0x{mm2s:08x}",
                    "mm2s_flags": decode_axi_dmasr(mm2s),
                    "err_decode": "MISSING_TLAST",
                    "tlast_gap": tlast_gap,
                },
            }

        return 200, {
            "ok": True,
            "length_bytes": length,
            "offset_bytes": offset,
            "crosses_4k": crosses_4k,
            "dma_status": {
                "s2mm_dmasr": "0x00001002",
                "s2mm_flags": decode_axi_dmasr(0x00001002),
                "mm2s_dmasr": "0x00001002",
                "mm2s_flags": decode_axi_dmasr(0x00001002),
            },
        }


def make_handler(state: BoardState):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
            return

        def _send_json(self, code: int, payload: dict[str, Any]) -> None:
            raw = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _read_json(self) -> dict[str, Any]:
            n = int(self.headers.get("Content-Length", "0"))
            if n <= 0:
                return {}
            return json.loads(self.rfile.read(n).decode("utf-8"))

        def do_GET(self) -> None:  # noqa: N802
            if self.path == "/health":
                self._send_json(
                    200,
                    {
                        "ok": True,
                        "board": state.board,
                        "profile": state.profile,
                        "mode": "mock" if state.mock else "pynq",
                        "fault_mode": state.fault_mode,
                        "temp_c": read_xadc_temp_c(state.temp_c),
                    },
                )
                return
            self._send_json(404, {"ok": False, "error": "not found"})

        def do_POST(self) -> None:  # noqa: N802
            try:
                body = self._read_json()
            except json.JSONDecodeError as exc:
                self._send_json(400, {"ok": False, "error": f"invalid JSON: {exc}"})
                return

            if self.path == "/deploy":
                code, resp = state.deploy(body)
            elif self.path == "/run":
                code, resp = state.run_test(body)
            elif self.path == "/dma/probe":
                code, resp = state.dma_probe(body)
            elif self.path == "/reset":
                code, resp = state.reset()
            else:
                code, resp = 404, {"ok": False, "error": "not found"}
            self._send_json(code, resp)

    return Handler


def build_server(host: str, port: int, board: str, mock: bool, fault_mode: str) -> ThreadingHTTPServer:
    state = BoardState(board=board, mock=mock, fault_mode=fault_mode)
    return ThreadingHTTPServer((host, port), make_handler(state))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="fpga-hild", description="Board daemon for fpga-hil v0.2.0.")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument(
        "--board",
        default="pynq-z2",
        choices=("pynq-z2", "pynq-zu", "z2", "zu"),
        help="Target board profile (supported: pynq-z2, pynq-zu)",
    )
    parser.add_argument("--mock", action="store_true", help="Run without physical FPGA hardware")
    parser.add_argument(
        "--fault-mode",
        choices=("none", "cross4k", "tlast"),
        default="none",
        help="Optional synthetic DMA fault injection mode (for testing fuzz-dma)",
    )
    args = parser.parse_args(argv)

    board = normalize_board(args.board)
    server = build_server(args.host, args.port, board, args.mock, args.fault_mode)
    print(
        f"fpga-hild v0.2.0 listening on http://{args.host}:{args.port} "
        f"(board={board}, mode={'mock' if args.mock else 'pynq'}, fault={args.fault_mode})",
        flush=True,
    )
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
