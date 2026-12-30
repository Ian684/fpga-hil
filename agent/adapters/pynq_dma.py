"""Reusable AXI DMA helper for PYNQ-Z2 (32-bit) and PYNQ-ZU (64-bit).

Pure Python standard library at import time; `pynq` / `numpy` are imported lazily
only when instantiating a live overlay runner.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

DMASR_HALTED = 1 << 0
DMASR_IDLE = 1 << 1
DMASR_INT_ERR = 1 << 4
DMASR_SLV_ERR = 1 << 5
DMASR_DEC_ERR = 1 << 6
DMASR_SG_INT_ERR = 1 << 8
DMASR_SG_SLV_ERR = 1 << 9
DMASR_SG_DEC_ERR = 1 << 10

DMACR_RESET = 1 << 2
PAGE_4K = 4096


@dataclass(frozen=True)
class DmaTransferChunk:
    offset_bytes: int
    length_bytes: int


def decode_dmasr(val: int) -> list[str]:
    """Decode Xilinx AXI DMA status register (MM2S_DMASR / S2MM_DMASR) bits."""
    mapping = (
        (DMASR_HALTED, "HALTED"),
        (DMASR_IDLE, "IDLE"),
        (DMASR_INT_ERR, "DMA_INT_ERR"),
        (DMASR_SLV_ERR, "DMA_SLV_ERR"),
        (DMASR_DEC_ERR, "DMA_DEC_ERR"),
        (DMASR_SG_INT_ERR, "SG_INT_ERR"),
        (DMASR_SG_SLV_ERR, "SG_SLV_ERR"),
        (DMASR_SG_DEC_ERR, "SG_DEC_ERR"),
    )
    return [name for mask, name in mapping if val & mask]


def split_4k_transfers(offset_bytes: int, length_bytes: int) -> list[DmaTransferChunk]:
    """Split a contiguous buffer transfer so no chunk crosses a 4 KiB AXI boundary."""
    if length_bytes <= 0:
        return []
    chunks: list[DmaTransferChunk] = []
    cur = offset_bytes
    rem = length_bytes
    while rem > 0:
        page_end = ((cur // PAGE_4K) + 1) * PAGE_4K
        take = min(rem, page_end - cur)
        chunks.append(DmaTransferChunk(offset_bytes=cur, length_bytes=take))
        cur += take
        rem -= take
    return chunks


class PynqDmaRunner:
    """Thin wrapper over `overlay.axi_dma` supporting Z2 (32-bit) and ZU (64-bit)."""

    def __init__(self, overlay: Any, dma_name: str = "axi_dma_0", addr_width: int = 32) -> None:
        self.overlay = overlay
        self.dma_name = dma_name
        self.addr_width = addr_width
        self.dma = getattr(overlay, dma_name)

    def read_status(self) -> dict[str, Any]:
        mm2s = int(self.dma.read(0x04))
        s2mm = int(self.dma.read(0x34))
        return {
            "mm2s_dmasr": f"0x{mm2s:08x}",
            "mm2s_flags": decode_dmasr(mm2s),
            "s2mm_dmasr": f"0x{s2mm:08x}",
            "s2mm_flags": decode_dmasr(s2mm),
        }

    def soft_reset(self) -> None:
        self.dma.write(0x00, DMACR_RESET)
        self.dma.write(0x30, DMACR_RESET)

    def roundtrip_bytes(self, input_data: bytes, expected_len: int, timeout_s: float = 5.0) -> bytes:
        from pynq import allocate  # type: ignore[import-not-found]
        import numpy as np  # type: ignore[import-not-found]

        in_buf = allocate(shape=(len(input_data),), dtype=np.uint8)
        out_buf = allocate(shape=(expected_len,), dtype=np.uint8)
        try:
            in_buf[:] = np.frombuffer(input_data, dtype=np.uint8)
            in_buf.flush()
            self.dma.recvchannel.transfer(out_buf)
            self.dma.sendchannel.transfer(in_buf)
            self.dma.sendchannel.wait(timeout=timeout_s)
            self.dma.recvchannel.wait(timeout=timeout_s)
            out_buf.invalidate()
            return bytes(out_buf.tobytes())
        finally:
            in_buf.freebuffer()
            out_buf.freebuffer()
