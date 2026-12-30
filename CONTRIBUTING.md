# Contributing to fpga-hil

Thanks for your interest in contributing!

## Reporting Bugs
Open an issue with the **Bug report** template, including your command, OS, config file, and any generated `repro_dma_hang.py` counterexample.

## Pull Requests
1. Keep the Rust CLI zero-dependency (`std` only) and the Python daemon standard-library only (except optional hardware libraries like `pynq`).
2. Add unit or integration tests (`cargo test`, `python -m unittest discover -s agent`).
3. Preserve deterministic `schema_version: "1.0"` JSON output and exit codes (`0`/`1`/`2`).
