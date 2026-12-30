import base64
import hashlib
import json
import threading
import unittest
import urllib.error
import urllib.request

from fpga_hild import build_server, decode_axi_dmasr, first_mismatch, normalize_board


class DaemonTests(unittest.TestCase):
    def _post(self, url: str, data: dict) -> tuple[int, dict]:
        req = urllib.request.Request(
            url,
            data=json.dumps(data).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=3) as resp:
                return resp.status, json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as exc:
            return exc.code, json.loads(exc.read().decode("utf-8"))

    def test_helpers(self) -> None:
        self.assertIsNone(first_mismatch(b"abc", b"abc"))
        diff = first_mismatch(b"axc", b"abc")
        self.assertEqual(diff["offset"], 1)
        self.assertEqual(diff["expected_hex"], "0x62")
        self.assertEqual(diff["actual_hex"], "0x78")
        self.assertIn("HALTED", decode_axi_dmasr(0x00000001))
        self.assertIn("IDLE", decode_axi_dmasr(0x00001002))
        self.assertEqual(normalize_board("z2"), "pynq-z2")
        self.assertEqual(normalize_board("zu"), "pynq-zu")
        with self.assertRaises(ValueError):
            normalize_board("kv260")

    def test_zu_profile_and_board_mismatch_rejected(self) -> None:
        srv = build_server("127.0.0.1", 0, "pynq-zu", mock=True, fault_mode="none")
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=3) as resp:
                health = json.loads(resp.read().decode("utf-8"))
            self.assertEqual(health["board"], "pynq-zu")
            self.assertEqual(health["profile"]["part"], "xczu5eg-sfvc784-1-e")

            code, body = self._post(
                f"http://127.0.0.1:{port}/deploy",
                {
                    "project": "demo",
                    "board": "pynq-z2",
                    "bitstream_sha256": "a" * 64,
                    "hwh_sha256": "b" * 64,
                    "bundle_sha256": "c" * 64,
                },
            )
            self.assertEqual(code, 400)
            self.assertIn("pynq-zu", body["error"])
        finally:
            srv.shutdown()
            srv.server_close()

    def test_deploy_verify_sha_run_and_reset_mock(self) -> None:
        srv = build_server("127.0.0.1", 0, "pynq-z2", mock=True, fault_mode="none")
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            bit = b"FAKE_BITSTREAM"
            hwh = b"<HWH/>"
            bad_code, _ = self._post(
                f"http://127.0.0.1:{port}/deploy",
                {
                    "project": "fault-v",
                    "board": "pynq-z2",
                    "bitstream_sha256": "0" * 64,
                    "bitstream_b64": base64.b64encode(bit).decode(),
                    "hwh_sha256": hashlib.sha256(hwh).hexdigest(),
                    "hwh_b64": base64.b64encode(hwh).decode(),
                    "bundle_sha256": "ccc",
                },
            )
            self.assertEqual(bad_code, 400)

            code, body = self._post(
                f"http://127.0.0.1:{port}/deploy",
                {
                    "project": "fault-v",
                    "board": "pynq-z2",
                    "bitstream_sha256": hashlib.sha256(bit).hexdigest(),
                    "bitstream_b64": base64.b64encode(bit).decode(),
                    "hwh_sha256": hashlib.sha256(hwh).hexdigest(),
                    "hwh_b64": base64.b64encode(hwh).decode(),
                    "bundle_sha256": "ccc",
                },
            )
            self.assertEqual(code, 200)
            self.assertEqual(body["mode"], "mock")

            inp = b"in123"
            gold = b"out123"
            code, body = self._post(
                f"http://127.0.0.1:{port}/run",
                {
                    "name": "cnn",
                    "input_sha256": hashlib.sha256(inp).hexdigest(),
                    "input_b64": base64.b64encode(inp).decode(),
                    "golden_sha256": hashlib.sha256(gold).hexdigest(),
                    "golden_b64": base64.b64encode(gold).decode(),
                    "repeats": 2,
                },
            )
            self.assertEqual(code, 200)
            self.assertEqual(body["status"], "PASS")
            self.assertEqual(body["mode"], "mock")

            rcode, rbody = self._post(f"http://127.0.0.1:{port}/reset", {})
            self.assertEqual(rcode, 200)
            self.assertTrue(rbody["ok"])
        finally:
            srv.shutdown()
            srv.server_close()

    def test_dma_cross4k_fault_injection(self) -> None:
        srv = build_server("127.0.0.1", 0, "pynq-z2", mock=True, fault_mode="cross4k")
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            bad_code, bad_body = self._post(
                f"http://127.0.0.1:{port}/dma/probe",
                {"length_bytes": 256, "offset_bytes": 4032, "burst_bytes": 256},
            )
            self.assertEqual(bad_code, 500)
            self.assertEqual(bad_body["dma_status"]["err_decode"], "CROSS_4K_BOUNDARY")
            self.assertIn("HALTED", bad_body["dma_status"]["s2mm_flags"])
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main()
