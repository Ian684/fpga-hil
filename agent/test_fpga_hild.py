import json
import threading
import unittest
import urllib.error
import urllib.request

from fpga_hild import build_server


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

    def test_deploy_and_run_mock(self) -> None:
        srv = build_server("127.0.0.1", 0, "pynq-z2", mock=True, fault_mode="none")
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            code, body = self._post(
                f"http://127.0.0.1:{port}/deploy",
                {
                    "project": "fault-v",
                    "board": "pynq-z2",
                    "bitstream_sha256": "aaa",
                    "hwh_sha256": "bbb",
                    "bundle_sha256": "ccc",
                },
            )
            self.assertEqual(code, 200)
            self.assertTrue(body["ok"])

            code, body = self._post(
                f"http://127.0.0.1:{port}/run",
                {"name": "cnn", "input_bytes": 256, "repeats": 2},
            )
            self.assertEqual(code, 200)
            self.assertEqual(body["status"], "PASS")
            self.assertEqual(body["repeats"], 2)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_dma_cross4k_fault_injection(self) -> None:
        srv = build_server("127.0.0.1", 0, "pynq-z2", mock=True, fault_mode="cross4k")
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            ok_code, ok_body = self._post(
                f"http://127.0.0.1:{port}/dma/probe",
                {"length_bytes": 64, "offset_bytes": 0, "burst_bytes": 64},
            )
            self.assertEqual(ok_code, 200)
            self.assertTrue(ok_body["ok"])

            bad_code, bad_body = self._post(
                f"http://127.0.0.1:{port}/dma/probe",
                {"length_bytes": 256, "offset_bytes": 4032, "burst_bytes": 256},
            )
            self.assertEqual(bad_code, 500)
            self.assertFalse(bad_body["ok"])
            self.assertEqual(bad_body["dma_status"]["err_decode"], "CROSS_4K_BOUNDARY")
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main()
