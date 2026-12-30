import hashlib
import json
import threading
import unittest
import urllib.error
import urllib.request

from adapters.pynq_dma import decode_dmasr, split_4k_transfers
from fpga_hild import build_server, first_mismatch, normalize_board


class DaemonTests(unittest.TestCase):
    def _req(self, url: str, data: bytes, content_type: str = "application/json", token: str | None = None) -> tuple[int, dict]:
        headers = {"Content-Type": content_type}
        if token:
            headers["Authorization"] = f"Bearer {token}"
        req = urllib.request.Request(url, data=data, headers=headers, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=3) as resp:
                return resp.status, json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as exc:
            return exc.code, json.loads(exc.read().decode("utf-8"))

    def test_helpers_and_4k_splitter(self) -> None:
        self.assertIsNone(first_mismatch(b"abc", b"abc"))
        self.assertEqual(first_mismatch(b"axc", b"abc")["offset"], 1)
        self.assertIn("HALTED", decode_dmasr(0x00000001))
        self.assertIn("IDLE", decode_dmasr(0x00001002))
        self.assertEqual(normalize_board("z2"), "pynq-z2")
        self.assertEqual(normalize_board("zu"), "pynq-zu")
        with self.assertRaises(ValueError):
            normalize_board("kv260")

        chunks = split_4k_transfers(4032, 256)
        self.assertEqual([(c.offset_bytes, c.length_bytes) for c in chunks], [(4032, 64), (4096, 192)])

    def test_chunked_upload_auth_run_and_reset(self) -> None:
        srv = build_server("127.0.0.1", 0, "pynq-z2", mock=True, token="secret123")
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            # Unauthorized rejected
            c401, _ = self._req(f"http://127.0.0.1:{port}/reset", b"{}")
            self.assertEqual(c401, 401)

            bit = b"A" * 2048 + b"B" * 1024
            bit_sha = hashlib.sha256(bit).hexdigest()
            hwh = b"<HWH/>"
            hwh_sha = hashlib.sha256(hwh).hexdigest()

            c1, _ = self._req(
                f"http://127.0.0.1:{port}/upload?name=design.bit&offset=0&final=0",
                bit[:2048],
                "application/octet-stream",
                token="secret123",
            )
            self.assertEqual(c1, 200)
            c2, _ = self._req(
                f"http://127.0.0.1:{port}/upload?name=design.bit&offset=2048&final=1&sha256={bit_sha}",
                bit[2048:],
                "application/octet-stream",
                token="secret123",
            )
            self.assertEqual(c2, 200)
            c3, _ = self._req(
                f"http://127.0.0.1:{port}/upload?name=design.hwh&offset=0&final=1&sha256={hwh_sha}",
                hwh,
                "application/octet-stream",
                token="secret123",
            )
            self.assertEqual(c3, 200)

            dep_code, dep_body = self._req(
                f"http://127.0.0.1:{port}/deploy",
                json.dumps({
                    "project": "fault-v",
                    "board": "pynq-z2",
                    "bitstream_sha256": bit_sha,
                    "hwh_sha256": hwh_sha,
                    "bundle_sha256": "deadbeef",
                }).encode(),
                token="secret123",
            )
            self.assertEqual(dep_code, 200)
            self.assertEqual(dep_body["mode"], "mock")

            inp = b"in123"
            gold = b"out123"
            self._req(
                f"http://127.0.0.1:{port}/upload?name=in_t.bin&offset=0&final=1&sha256={hashlib.sha256(inp).hexdigest()}",
                inp, "application/octet-stream", token="secret123",
            )
            self._req(
                f"http://127.0.0.1:{port}/upload?name=gold_t.bin&offset=0&final=1&sha256={hashlib.sha256(gold).hexdigest()}",
                gold, "application/octet-stream", token="secret123",
            )
            rc, rb = self._req(
                f"http://127.0.0.1:{port}/run",
                json.dumps({"name": "t", "input_name": "in_t.bin", "golden_name": "gold_t.bin", "repeats": 2}).encode(),
                token="secret123",
            )
            self.assertEqual(rc, 200)
            self.assertEqual(rb["status"], "PASS")
        finally:
            srv.shutdown()
            srv.server_close()

    def test_zu_profile_and_cache_fault_mode(self) -> None:
        srv = build_server("127.0.0.1", 0, "pynq-zu", mock=True, fault_mode="cache")
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=3) as resp:
                h = json.loads(resp.read().decode("utf-8"))
            self.assertEqual(h["board"], "pynq-zu")
            self.assertEqual(h["profile"]["dma_addr_width"], 64)

            bad_code, bad_body = self._req(
                f"http://127.0.0.1:{port}/dma/probe",
                json.dumps({"length_bytes": 128, "offset_bytes": 32, "cache_dirty": True}).encode(),
            )
            self.assertEqual(bad_code, 500)
            self.assertEqual(bad_body["dma_status"]["err_decode"], "CACHE_COHERENCY")
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main()
