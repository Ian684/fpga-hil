#!/usr/bin/env python3
"""fpga-hild v0.8.0: Zero-dependency daemon for PYNQ-Z2 and PYNQ-ZU.

Features:
- Chunked binary `/upload` with board-side SHA-256 verification
- Optional Bearer token auth (`--token` / `FPGA_HIL_TOKEN`)
- Explicit board profiles: `pynq-z2` (Zynq-7020 / XADC) and `pynq-zu` (XCZU5EG / AMS-SysMon)
- AXI DMA `DMASR` bit decoding, byte-level golden diff, `/reset`, `--mock`, and `--fault-mode`
"""

from __future__ import annotations

import argparse
import glob
import hashlib
import json
import os
import re
import sys
import tempfile
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlparse

from adapters.pynq_dma import decode_dmasr

SAFE_NAME_RE = re.compile(r"^[A-Za-z0-9._-]+$")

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


def read_board_temp_c(sensor: str, fallback: float = 47.5) -> float:
    """Read Linux IIO die temperature (XADC on Z2, AMS/SysMon on ZU)."""
    for raw_path in sorted(glob.glob("/sys/bus/iio/devices/iio:device*/in_temp0_raw")):
        try:
            dev_dir = Path(raw_path).parent
            name_p = dev_dir / "name"
            dev_name = name_p.read_text(encoding="utf-8").strip().lower() if name_p.exists() else ""
            if sensor == "xadc" and dev_name and "xadc" not in dev_name:
                continue
            if sensor == "ams-sysmon" and dev_name and ("ams" not in dev_name and "sysmon" not in dev_name):
                continue
            raw = float(Path(raw_path).read_text(encoding="utf-8").strip())
            scale = float((dev_dir / "in_temp0_scale").read_text(encoding="utf-8").strip())
            offset_p = dev_dir / "in_temp0_offset"
            offset = float(offset_p.read_text(encoding="utf-8").strip()) if offset_p.exists() else 0.0
            return round(((raw + offset) * scale) / 1000.0, 1)
        except (OSError, ValueError):
            continue
    return fallback


def first_mismatch(actual: bytes, golden: bytes) -> dict[str, Any] | None:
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


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(65536):
            h.update(chunk)
    return h.hexdigest()


class BoardState:
    def __init__(
        self,
        board: str,
        mock: bool,
        fault_mode: str = "none",
        token: str | None = None,
        workdir: Path | None = None,
    ) -> None:
        self.board = normalize_board(board)
        self.profile = BOARD_PROFILES[self.board]
        self.mock = mock
        self.fault_mode = fault_mode
        self.token = token or ""
        self.workdir = workdir or Path(tempfile.mkdtemp(prefix="fpga-hild-"))
        self.workdir.mkdir(parents=True, exist_ok=True)
        self.staged: dict[str, Path] = {}
        self.deployed: dict[str, Any] | None = None
        self.overlay = None
        self.temp_c = 47.5 if self.board == "pynq-z2" else 52.0

    def upload_chunk(
        self, name: str, offset: int, is_final: bool, expected_sha: str | None, data: bytes
    ) -> tuple[int, dict[str, Any]]:
        if not SAFE_NAME_RE.match(name) or ".." in name:
            return 400, {"ok": False, "error": f"invalid artifact name '{name}'"}
        if offset < 0:
            return 400, {"ok": False, "error": "offset must be >= 0"}

        dest = self.workdir / name
        mode = "wb" if offset == 0 else "r+b"
        if mode == "r+b" and not dest.exists():
            return 409, {"ok": False, "error": f"missing prior chunks for '{name}'"}
        with dest.open(mode) as f:
            f.seek(offset)
            f.write(data)

        if is_final:
            actual = sha256_file(dest)
            if expected_sha and actual != expected_sha:
                dest.unlink(missing_ok=True)
                return 400, {
                    "ok": False,
                    "error": f"SHA-256 mismatch for '{name}': expected {expected_sha[:12]}, got {actual[:12]}",
                }
            self.staged[name] = dest
            return 200, {"ok": True, "name": name, "sha256": actual, "bytes": dest.stat().st_size}

        return 200, {"ok": True, "name": name, "offset": offset, "received": len(data)}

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
            return 400, {
                "ok": False,
                "error": f"bundle targets '{req_board}', but daemon is configured for '{self.board}'",
            }

        bit_path = self.staged.get("design.bit")
        hwh_path = self.staged.get("design.hwh")
        if bit_path and sha256_file(bit_path) != req["bitstream_sha256"]:
            return 400, {"ok": False, "error": "staged design.bit SHA-256 mismatch"}
        if hwh_path and sha256_file(hwh_path) != req["hwh_sha256"]:
            return 400, {"ok": False, "error": "staged design.hwh SHA-256 mismatch"}

        if not self.mock:
            if bit_path is None:
                return 400, {"ok": False, "error": "live pynq mode requires uploaded design.bit"}
            try:
                from pynq import Overlay  # type: ignore[import-not-found]
            except ImportError as exc:
                return 503, {"ok": False, "error": f"pynq package not installed: {exc}"}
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
            "deployed_at": time.time(),
        }
        return 200, {"ok": True, "mode": "mock" if self.mock else "pynq", "deployed": self.deployed}

    def run_test(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        if self.deployed is None:
            return 409, {"status": "FAIL", "reason": "no bitstream deployed"}

        in_path = self.staged.get(req.get("input_name", ""))
        gold_path = self.staged.get(req.get("golden_name", ""))
        in_raw = in_path.read_bytes() if in_path and in_path.exists() else b""
        golden_raw = gold_path.read_bytes() if gold_path and gold_path.exists() else None
        in_bytes = len(in_raw) if in_raw else int(req.get("input_bytes", 64))
        repeats = max(1, int(req.get("repeats", 1)))

        latencies = []
        actual_out = golden_raw if golden_raw is not None else b""
        for _ in range(repeats):
            t0 = time.perf_counter()
            if self.mock:
                _ = hashlib.sha256(in_raw + self.deployed["bundle_sha256"].encode()).digest()
                base = 0.0008 if self.board == "pynq-zu" else 0.0014
                time.sleep(base + min(in_bytes, 4096) / 10_000_000)
            else:
                return 501, {
                    "name": req.get("name", "unnamed"),
                    "status": "FAIL",
                    "reason": "Overlay loaded; wire your accelerator DMA runner via adapters.pynq_dma.PynqDmaRunner.",
                }
            latencies.append((time.perf_counter() - t0) * 1000.0)

        mismatch = first_mismatch(actual_out, golden_raw) if golden_raw is not None else None
        avg_ms = sum(latencies) / len(latencies)
        max_ms = max(latencies)
        base_temp = 47.2 if self.board == "pynq-z2" else 51.8
        self.temp_c = read_board_temp_c(
            self.profile["temp_sensor"], round(base_temp + min(in_bytes, 4096) / 2048.0, 1)
        )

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
        if not self.mock and "design.bit" in self.staged:
            try:
                from pynq import Overlay  # type: ignore[import-not-found]
                self.overlay = Overlay(str(self.staged["design.bit"]))
            except Exception as exc:  # noqa: BLE001
                return 500, {"ok": False, "error": f"soft reset reload failed: {exc}"}
        return 200, {"ok": True, "mode": "mock" if self.mock else "pynq", "reset_at": time.time()}

    def dma_probe(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        length = int(req.get("length_bytes", 0))
        offset = int(req.get("offset_bytes", 0))
        tlast_gap = int(req.get("tlast_gap", 0))
        cache_dirty = bool(req.get("cache_dirty", False))
        crosses_4k = length > 0 and (offset // 4096) != ((offset + length - 1) // 4096)

        if self.fault_mode in ("cross4k", "multi") and crosses_4k:
            return 500, {
                "ok": False,
                "reason": "AXI DMA S2MM hang: transfer crosses 4KB boundary without split",
                "dma_status": {
                    "s2mm_dmasr": "0x00000001",
                    "s2mm_flags": decode_dmasr(0x00000001),
                    "mm2s_dmasr": "0x00001002",
                    "mm2s_flags": decode_dmasr(0x00001002),
                    "err_decode": "CROSS_4K_BOUNDARY",
                    "length_bytes": length,
                    "offset_bytes": offset,
                },
            }

        if self.fault_mode in ("tlast", "multi") and tlast_gap > 0:
            return 500, {
                "ok": False,
                "reason": f"AXI4-Stream TLAST missing/delayed by {tlast_gap} cycles",
                "dma_status": {
                    "s2mm_dmasr": "0x00000001",
                    "s2mm_flags": decode_dmasr(0x00000001),
                    "mm2s_dmasr": "0x00000000",
                    "mm2s_flags": decode_dmasr(0x00000000),
                    "err_decode": "MISSING_TLAST",
                    "tlast_gap": tlast_gap,
                },
            }

        if self.fault_mode in ("cache", "multi") and cache_dirty:
            return 500, {
                "ok": False,
                "reason": "Stale DMA buffer detected (missing cache flush/invalidate)",
                "dma_status": {
                    "s2mm_dmasr": "0x00001002",
                    "s2mm_flags": decode_dmasr(0x00001002),
                    "mm2s_dmasr": "0x00001002",
                    "mm2s_flags": decode_dmasr(0x00001002),
                    "err_decode": "CACHE_COHERENCY",
                },
            }

        return 200, {
            "ok": True,
            "board": self.board,
            "length_bytes": length,
            "offset_bytes": offset,
            "crosses_4k": crosses_4k,
            "dma_status": {
                "s2mm_dmasr": "0x00001002",
                "s2mm_flags": decode_dmasr(0x00001002),
                "mm2s_dmasr": "0x00001002",
                "mm2s_flags": decode_dmasr(0x00001002),
            },
        }


def make_handler(state: BoardState):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
            return

        def _authorized(self) -> bool:
            if not state.token:
                return True
            hdr = self.headers.get("Authorization", "")
            return hdr == f"Bearer {state.token}"

        def _send_json(self, code: int, payload: dict[str, Any]) -> None:
            raw = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _read_bytes(self) -> bytes:
            n = int(self.headers.get("Content-Length", "0"))
            return self.rfile.read(n) if n > 0 else b""

        def do_GET(self) -> None:  # noqa: N802
            parsed = urlparse(self.path)
            if parsed.path == "/health":
                self._send_json(
                    200,
                    {
                        "ok": True,
                        "board": state.board,
                        "profile": state.profile,
                        "mode": "mock" if state.mock else "pynq",
                        "auth_required": bool(state.token),
                        "fault_mode": state.fault_mode,
                        "temp_c": read_board_temp_c(state.profile["temp_sensor"], state.temp_c),
                    },
                )
                return
            self._send_json(404, {"ok": False, "error": "not found"})

        def do_POST(self) -> None:  # noqa: N802
            if not self._authorized():
                self._send_json(401, {"ok": False, "error": "unauthorized"})
                return

            parsed = urlparse(self.path)
            if parsed.path == "/upload":
                qs = parse_qs(parsed.query)
                name = (qs.get("name") or [""])[0]
                offset = int((qs.get("offset") or ["0"])[0])
                is_final = (qs.get("final") or ["0"])[0] == "1"
                expected_sha = (qs.get("sha256") or [None])[0]
                code, resp = state.upload_chunk(name, offset, is_final, expected_sha, self._read_bytes())
                self._send_json(code, resp)
                return

            raw = self._read_bytes()
            try:
                body = json.loads(raw.decode("utf-8")) if raw else {}
            except json.JSONDecodeError as exc:
                self._send_json(400, {"ok": False, "error": f"invalid JSON: {exc}"})
                return

            if parsed.path == "/deploy":
                code, resp = state.deploy(body)
            elif parsed.path == "/run":
                code, resp = state.run_test(body)
            elif parsed.path == "/dma/probe":
                code, resp = state.dma_probe(body)
            elif parsed.path == "/reset":
                code, resp = state.reset()
            else:
                code, resp = 404, {"ok": False, "error": "not found"}
            self._send_json(code, resp)

    return Handler


def build_server(
    host: str, port: int, board: str, mock: bool, fault_mode: str = "none", token: str | None = None
) -> ThreadingHTTPServer:
    state = BoardState(board=board, mock=mock, fault_mode=fault_mode, token=token)
    return ThreadingHTTPServer((host, port), make_handler(state))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="fpga-hild", description="Board daemon for fpga-hil v0.8.0.")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument(
        "--board",
        default="pynq-z2",
        choices=("pynq-z2", "pynq-zu", "z2", "zu"),
        help="Target board profile (supported: pynq-z2, pynq-zu)",
    )
    parser.add_argument("--token", default=os.environ.get("FPGA_HIL_TOKEN", ""), help="Optional Bearer token")
    parser.add_argument("--mock", action="store_true", help="Run in offline simulation mode")
    parser.add_argument(
        "--fault-mode",
        choices=("none", "cross4k", "tlast", "cache", "multi"),
        default="none",
        help="Synthetic DMA fault injection mode (for testing fuzz-dma)",
    )
    args = parser.parse_args(argv)

    board = normalize_board(args.board)
    server = build_server(args.host, args.port, board, args.mock, args.fault_mode, token=args.token or None)
    print(
        f"fpga-hild v0.8.0 listening on http://{args.host}:{args.port} "
        f"(board={board}, mode={'mock' if args.mock else 'pynq'}, auth={'on' if args.token else 'off'}, fault={args.fault_mode})",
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
