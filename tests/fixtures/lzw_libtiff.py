#!/usr/bin/env python3
"""Genera lzw-libtiff.bin: datos LZW producidos por libtiff (vía Pillow).

Uso (requiere Pillow): python tests/fixtures/lzw_libtiff.py

El LZW de TIFF es el mismo que el de PDF con /EarlyChange 1. Este vector es
una implementación ajena a pdfu, así que valida el ancho de los códigos
(9 → 12 bits) y el ClearTable con la tabla llena. Los datos originales son
8192 bytes de un generador congruencial que la prueba de Rust recalcula.
"""

import io
import struct
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
WIDTH, HEIGHT = 128, 64  # escala de grises, una sola tira


def pseudo_random_bytes(count):
    state, out = 1, bytearray()
    for _ in range(count):
        state = (state * 1103515245 + 12345) % (1 << 31)
        out.append((state >> 16) & 0xFF)
    return bytes(out)


def single_strip(tiff):
    """Bytes de la única tira de un TIFF little-endian."""
    assert tiff[:4] == b"II*\x00"
    (ifd,) = struct.unpack_from("<I", tiff, 4)
    (count,) = struct.unpack_from("<H", tiff, ifd)
    tags = {}
    for i in range(count):
        tag, kind, n, value = struct.unpack_from("<HHII", tiff, ifd + 2 + 12 * i)
        if kind == 3 and n == 1:  # SHORT en línea
            value &= 0xFFFF
        tags[tag] = (n, value)
    assert tags[259][1] == 5, "compresión LZW"
    assert tags[273][0] == 1, "una sola tira"
    offset, length = tags[273][1], tags[279][1]
    return tiff[offset : offset + length]


def main():
    raw = pseudo_random_bytes(WIDTH * HEIGHT)
    buffer = io.BytesIO()
    Image.frombytes("L", (WIDTH, HEIGHT), raw).save(
        buffer, format="TIFF", compression="tiff_lzw", rowsperstrip=HEIGHT
    )
    (HERE / "lzw-libtiff.bin").write_bytes(single_strip(buffer.getvalue()))


if __name__ == "__main__":
    main()
