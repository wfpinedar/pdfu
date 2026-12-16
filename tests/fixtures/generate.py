#!/usr/bin/env python3
"""Genera los PDFs de prueba de tests/fixtures/ de forma determinista.

Uso: python tests/fixtures/generate.py

Cada fixture ejercita un caso concreto del parser (ver README.md). Los offsets
de la xref se calculan aquí, así que no hay que editar los PDF a mano.
"""

import base64
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
BINARY_COMMENT = b"%\xe2\xe3\xcf\xd3\n"
CONTENT = b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET"
# Texto largo: su codificación LZW pasa de códigos de 9 a 10 bits.
LONG_TEXT = b"".join(
    b"%d: El veloz murcielago hindu comia feliz cardillo y kiwi.\n" % i for i in range(60)
)
# Tres filas de 4 bytes, como las de un xref stream con /W [1 2 1].
PNG_ROWS = [b"\x01\x00\x0f\x00", b"\x01\x01\x2c\x00", b"\x02\x00\x05\x01"]
RUN_LENGTH_DATA = b"a" * 10 + b"bcdefg" + b"\x00" * 200
FAKE_JPEG = b"\xff\xd8\xff\xd9"


class Writer:
    """Escribe objetos y secciones xref clásicas, llevando la cuenta de offsets.

    `junk` se antepone al archivo pero no cuenta para los offsets: simula un PDF
    válido al que se le añadió basura delante.
    """

    def __init__(self, version=b"1.7", junk=b""):
        self.junk = junk
        self.out = bytearray(b"%PDF-" + version + b"\n" + BINARY_COMMENT)
        self.pending = {}  # número -> (offset, generación) desde la última xref
        self.last_xref = None

    def obj(self, number, body, generation=0):
        self.pending[number] = (len(self.out), generation)
        self.out += b"%d %d obj\n" % (number, generation) + body + b"\nendobj\n"

    def stream(self, number, data, length=None, extra=b""):
        length = b"%d" % len(data) if length is None else length
        body = b"<< /Length " + length + extra + b" >>\nstream\n" + data + b"\nendstream"
        self.obj(number, body)

    def xref(self, trailer, with_free_head=True):
        offset = len(self.out)
        entries = dict(self.pending)
        if with_free_head:
            entries[0] = None
        self.out += b"xref\n"
        numbers = sorted(entries)
        runs, run = [], [numbers[0]]
        for n in numbers[1:]:
            if n == run[-1] + 1:
                run.append(n)
            else:
                runs.append(run)
                run = [n]
        runs.append(run)
        for run in runs:
            self.out += b"%d %d\n" % (run[0], len(run))
            for n in run:
                if entries[n] is None:
                    self.out += b"0000000000 65535 f \n"
                else:
                    off, gen = entries[n]
                    self.out += b"%010d %05d n \n" % (off, gen)
        if self.last_xref is not None:
            trailer += b" /Prev %d" % self.last_xref
        self.out += b"trailer\n<< " + trailer + b" >>\nstartxref\n%d\n%%%%EOF\n" % offset
        self.pending = {}
        self.last_xref = offset

    def save(self, name):
        (HERE / name).write_bytes(self.junk + bytes(self.out))


def zlib_compress(data):
    # Nivel fijo para que la salida sea la misma en cada ejecución.
    return zlib.compress(data, 6)


def png_up(rows):
    """Predictor PNG tipo 2 (Up) en todas las filas."""
    out, previous = bytearray(), bytes(len(rows[0]))
    for row in rows:
        out.append(2)
        out += bytes((b - p) % 256 for b, p in zip(row, previous))
        previous = row
    return bytes(out)


def lzw_encode(data, early_change=1):
    """LZW de PDF (§7.4.4.2). Devuelve los bytes y el número de códigos.

    El ancho de cada código sigue al decodificador, que añade cada entrada
    un código más tarde que el codificador.
    """
    codes = []
    table = {bytes([i]): i for i in range(256)}
    width, next_code, decoder_next, first = 9, 258, 258, True

    def emit(code):
        nonlocal width, decoder_next, first
        codes.append((code, width))
        if first:
            first = False
        elif decoder_next < 4096:
            decoder_next += 1
        if decoder_next + early_change >= 1 << width and width < 12:
            width += 1

    codes.append((256, width))  # ClearTable
    current = b""
    for byte in data:
        candidate = current + bytes([byte])
        if candidate in table:
            current = candidate
            continue
        emit(table[current])
        table[candidate] = next_code
        next_code += 1
        current = bytes([byte])
        assert next_code < 4095, "este generador no emite ClearTable a mitad"
    if current:
        emit(table[current])
    codes.append((257, width))  # EOD

    bits = "".join(format(code, "0%db" % w) for code, w in codes)
    bits += "0" * (-len(bits) % 8)
    return bytes(int(bits[i : i + 8], 2) for i in range(0, len(bits), 8)), len(codes)


def run_length_encode(data):
    out, i = bytearray(), 0
    while i < len(data):
        run = 1
        while i + run < len(data) and run < 128 and data[i + run] == data[i]:
            run += 1
        if run > 1:
            out += bytes([257 - run, data[i]])
        else:
            out += bytes([0, data[i]])
        i += run
    return bytes(out + b"\x80")


def one_page(writer, content_length=None, length_object=False):
    writer.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    writer.obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    writer.obj(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    )
    if length_object:
        writer.stream(4, CONTENT, length=b"6 0 R")
    else:
        writer.stream(4, CONTENT, length=content_length)
    writer.obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    if length_object:
        writer.obj(6, b"%d" % len(CONTENT))


def main():
    # PDF 1.7 mínimo y correcto.
    w = Writer()
    one_page(w)
    w.xref(b"/Size 6 /Root 1 0 R")
    w.save("minimal.pdf")

    # Actualización incremental: cambia el contenido (4) y añade /Info (6).
    w = Writer()
    one_page(w)
    w.xref(b"/Size 6 /Root 1 0 R")
    w.stream(4, b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET")
    w.obj(6, b"<< /Title (Incremental) >>")
    w.xref(b"/Size 7 /Root 1 0 R /Info 6 0 R", with_free_head=False)
    w.save("incremental.pdf")

    # /Length del contenido como referencia indirecta a otro objeto.
    w = Writer()
    one_page(w, length_object=True)
    w.xref(b"/Size 7 /Root 1 0 R")
    w.save("indirect-length.pdf")

    # /Length incorrecto: hay que recuperar los datos buscando endstream.
    w = Writer()
    one_page(w, content_length=b"9999")
    w.xref(b"/Size 6 /Root 1 0 R")
    w.save("wrong-length.pdf")

    # Basura antes de la cabecera; offsets relativos a %PDF-.
    w = Writer(junk=b"Content-Type: application/pdf\r\n\r\n")
    one_page(w)
    w.xref(b"/Size 6 /Root 1 0 R")
    w.save("junk-before-header.pdf")

    # Un stream por filtro y combinación; ver README.md.
    w = Writer()
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    w.obj(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    )
    w.stream(4, zlib_compress(CONTENT), extra=b" /Filter /FlateDecode")
    w.obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    w.stream(
        6,
        zlib_compress(png_up(PNG_ROWS)),
        extra=b" /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 4 >>",
    )
    lzw, codes = lzw_encode(LONG_TEXT)
    assert codes > 600, "el texto debe forzar códigos de 10 bits"
    w.stream(7, lzw, extra=b" /Filter /LZWDecode")
    w.stream(8, CONTENT.hex().upper().encode() + b">", extra=b" /Filter /ASCIIHexDecode")
    w.stream(9, base64.a85encode(CONTENT) + b"~>", extra=b" /Filter /ASCII85Decode")
    w.stream(10, run_length_encode(RUN_LENGTH_DATA), extra=b" /Filter /RunLengthDecode")
    w.stream(
        11,
        base64.a85encode(zlib_compress(CONTENT), wrapcol=64) + b"~>",
        extra=b" /Filter [/ASCII85Decode /FlateDecode]",
    )
    w.stream(
        12, zlib_compress(FAKE_JPEG), extra=b" /Filter [/FlateDecode /DCTDecode]"
    )
    w.stream(
        13,
        zlib_compress(png_up(PNG_ROWS)),
        extra=b" /Filter /FlateDecode /DecodeParms 14 0 R",
    )
    w.obj(14, b"<< /Predictor 12 /Columns 4 >>")
    w.stream(15, b"datos", extra=b" /Filter /Desconocido")
    lzw, _ = lzw_encode(LONG_TEXT, early_change=0)
    w.stream(16, lzw, extra=b" /Filter /LZWDecode /DecodeParms << /EarlyChange 0 >>")
    w.xref(b"/Size 17 /Root 1 0 R")
    w.save("filters.pdf")


if __name__ == "__main__":
    main()
