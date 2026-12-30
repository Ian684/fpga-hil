# Security Policy

## Reporting a Vulnerability
If you discover a security issue in **fpga-hil** (especially around the HTTP board daemon), please report it privately via GitHub's **Private Vulnerability Reporting** under the **Security** tab instead of opening a public issue.

Note: `agent/fpga_hild.py` is designed for trusted local/lab LAN use and defaults to binding `127.0.0.1`. Do not expose it directly to the public internet without authentication and TLS.
