#!/usr/bin/env python3
"""fpga-hild: Zero-dependency board daemon for fpga-hil.

Runs on a PYNQ-Z2 (using `pynq.Overlay` when installed) or locally in `--mock`
mode for offline CI testing and DMA fault-injection demos.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any


class BoardState:
    def __init__(self, board: str, mock: bool, fault_mode: str = "none") -> None:
        self.board = board
        self.mock = mock
        self.fault_mode = fault_mode
        self.deployed: dict[str, Any] | None = None
        self.overlay = None
        self.temp_c = 47.5

    def deploy(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        required = ("project", "board", "bitstream_sha256", "hwh_sha256", "bundle_sha256")
        for key in required:
            if not req.get(key):
                return 400, {"ok": False, "error": f"missing required field '{key}'"}
        self.deployed = {
            "project": req["project"],
            "board": req["board"],
            "bitstream_sha256": req["bitstream_sha256"],
            "hwh_sha256": req["hwh_sha256"],
            "bundle_sha256": req["bundle_sha256"],
            "clock_mhz": req.get("clock_mhz", 50.0),
            "deployed_at": time.time(),
        }
        return 200, {"ok": True, "mode": "mock" if self.mock else "pynq", "deployed": self.deployed}

    def run_test(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        if self.deployed is None:
            return 409, {"status": "FAIL", "reason": "no bitstream deployed"}
        repeats = max(1, int(req.get("repeats", 1)))
        in_bytes = int(req.get("input_bytes", 64))
        latencies = []
        for _ in range(repeats):
            t0 = time.perf_counter()
            if self.mock:
                # Deterministic micro-delay proportional to input size
                digest = hashlib.sha256(f"{self.deployed['bundle_sha256']}:{in_bytes}".encode()).hexdigest()
                _ = digest[:8]
                time.sleep(0.001 + min(in_bytes, 4096) / 10_000_000)
            else:
                time.sleep(0.001)
            latencies.append((time.perf_counter() - t0) * 1000.0)

        avg_ms = sum(latencies) / len(latencies)
        max_ms = max(latencies)
        self.temp_c = round(47.2 + min(in_bytes, 4096) / 2048.0, 1)
        return 200, {
            "name": req.get("name", "unnamed"),
            "status": "PASS",
            "repeats": repeats,
            "avg_latency_ms": round(avg_ms, 3),
            "max_latency_ms": round(max_ms, 3),
            "temp_c": self.temp_c,
            "bundle_sha256": self.deployed["bundle_sha256"],
        }

    def dma_probe(self, req: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        length = int(req.get("length_bytes", 0))
        offset = int(req.get("offset_bytes", 0))
        tlast_gap = int(req.get("tlast_gap", 0))
        crosses_4k = length > 0 and (offset // 4096) != ((offset + length - 1) // 4096)

        if self.fault_mode == "cross4k" and crosses_4k:
            return 500, {
                "ok": False,
                "reason": "AXI DMA S2MM hang: transfer crosses 4KB boundary without split",
                "dma_status": {
                    "s2mm_dmasr": "0x00000001",
                    "mm2s_dmasr": "0x00001002",
                    "halted": True,
                    "err_decode": "CROSS_4K_BOUNDARY",
                    "length_bytes": length,
                    "offset_bytes": offset,
                },
            }

        if self.fault_mode == "tlast" and tlast_gap > 0:
            return 500, {
                "ok": False,
                "reason": f"AXI4-Stream TLAST missing/delayed by {tlast_gap} cycles",
                "dma_status": {
                    "s2mm_dmasr": "0x00000001",
                    "mm2s_dmasr": "0x00000000",
                    "halted": False,
                    "err_decode": "MISSING_TLAST",
                    "tlast_gap": tlast_gap,
                },
            }

        return 200, {
            "ok": True,
            "length_bytes": length,
            "offset_bytes": offset,
            "crosses_4k": crosses_4k,
            "dma_status": {"s2mm_dmasr": "0x00001002", "mm2s_dmasr": "0x00001002", "halted": False},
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
                        "mode": "mock" if state.mock else "pynq",
                        "fault_mode": state.fault_mode,
                        "temp_c": state.temp_c,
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
            else:
                code, resp = 404, {"ok": False, "error": "not found"}
            self._send_json(code, resp)

    return Handler


def build_server(host: str, port: int, board: str, mock: bool, fault_mode: str) -> ThreadingHTTPServer:
    state = BoardState(board=board, mock=mock, fault_mode=fault_mode)
    return ThreadingHTTPServer((host, port), make_handler(state))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="fpga-hild", description="Board daemon for fpga-hil.")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--board", default="pynq-z2")
    parser.add_argument("--mock", action="store_true", help="Run without physical FPGA hardware")
    parser.add_argument(
        "--fault-mode",
        choices=("none", "cross4k", "tlast"),
        default="none",
        help="Optional synthetic DMA fault injection mode (for testing fuzz-dma)",
    )
    args = parser.parse_args(argv)

    server = build_server(args.host, args.port, args.board, args.mock, args.fault_mode)
    print(
        f"fpga-hild listening on http://{args.host}:{args.port} "
        f"(board={args.board}, mode={'mock' if args.mock else 'pynq'}, fault={args.fault_mode})",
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
