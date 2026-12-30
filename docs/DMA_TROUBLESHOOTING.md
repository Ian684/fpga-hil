# AXI DMA Troubleshooting Guide (PYNQ-Z2 & PYNQ-ZU)

Common causes of AXI DMA hangs and silent data corruption on Zynq-7000 (`pynq-z2`, 32-bit addr) and Zynq UltraScale+ (`pynq-zu`, 64-bit addr), and how `fpga-hil fuzz-dma` flags them.

## Quick Symptom Matrix

| Symptom / `err_decode` | Likely Cause | Fix |
| --- | --- | --- |
| `CROSS_4K_BOUNDARY` (`S2MM HALTED`) | A single AXI burst or transfer crosses a 4 KiB address page boundary. | Split transfers with `agent/adapters/pynq_dma.py::split_4k_transfers()`. |
| `MISSING_TLAST` (`MM2S` not idle) | Stream producer drops or delays `TLAST`, leaving `S2MM` waiting forever. | Assert `TLAST` on the exact final beat of each packet; verify with `vcd-diverge` / `ila-digest`. |
| `CACHE_COHERENCY` (stale output bytes) | Missing `in_buf.flush()` before DMA send or `out_buf.invalidate()` after receive. | Always use `allocate()` contiguous buffers and flush/invalidate around every transfer. |
| Unaligned length or offset failure | Accelerator assumes 4/8-byte aligned beats (`TDATA` width) without `TKEEP`. | Pad transfers to word width or implement `TKEEP` masking on the last beat. |
| `DMA_DEC_ERR` (`DMASR` bit 6) | Buffer physical address outside HP port / DDR window (common when porting Z2 32-bit code to ZU 64-bit). | Verify address width in `.hwh` and use `uint64` descriptor fields on `pynq-zu`. |

## Typical Debug Loop

1. Run `fpga-hil fuzz-dma --host <daemon> --board pynq-z2|pynq-zu --ila ila_report.json`.
2. Inspect the minimized case and `dma_status` flags (`MM2S_DMASR` / `S2MM_DMASR`).
3. Re-run the generated `repro_dma_hang.py` until your fix turns it into HTTP `200`.
4. Call `fpga-hil reset --host <daemon>` to recover a wedged channel between runs.
