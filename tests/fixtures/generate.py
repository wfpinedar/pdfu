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


def runs_of(numbers):
    """Agrupa números ordenados en tramos consecutivos (subsecciones xref)."""
    runs, run = [], [numbers[0]]
    for n in numbers[1:]:
        if n == run[-1] + 1:
            run.append(n)
        else:
            runs.append(run)
            run = [n]
    runs.append(run)
    return runs


class Writer:
    """Escribe objetos y secciones xref, llevando la cuenta de offsets.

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

    def objstm(self, number, objects, extra=b""):
        """Object stream con `objects` (número -> cuerpo).

        Devuelve las entradas de tipo 2 (número -> (stream, índice)).
        """
        header, body, compressed = [], b"", {}
        for index, (n, data) in enumerate(objects.items()):
            header.append(b"%d %d" % (n, len(body)))
            body += data + b"\n"
            compressed[n] = (number, index)
        head = b" ".join(header) + b"\n"
        extra = b" /Type /ObjStm /N %d /First %d /Filter /FlateDecode" % (
            len(objects), len(head)) + extra
        self.stream(number, zlib_compress(head + body), extra=extra)
        return compressed

    def xref(self, trailer, with_free_head=True, free=()):
        offset = len(self.out)
        entries = dict(self.pending)
        if with_free_head:
            entries[0] = None
        for n in free:
            entries[n] = None
        self.out += b"xref\n"
        for run in runs_of(sorted(entries)):
            self.out += b"%d %d\n" % (run[0], len(run))
            for n in run:
                if entries[n] is None:
                    self.out += b"0000000000 %05d f \n" % (65535 if n == 0 else 1)
                else:
                    off, gen = entries[n]
                    self.out += b"%010d %05d n \n" % (off, gen)
        if self.last_xref is not None:
            trailer += b" /Prev %d" % self.last_xref
        self.out += b"trailer\n<< " + trailer + b" >>\nstartxref\n%d\n%%%%EOF\n" % offset
        self.pending = {}
        self.last_xref = offset

    def xref_stream(self, number, trailer, compressed=None, widths=(1, 2, 2),
                    with_free_head=True, predictor=True):
        """Sección xref en forma de xref stream (objeto `number`) con las
        entradas pendientes, las comprimidas indicadas y la suya propia."""
        offset = len(self.out)
        entries = {n: (1, off, gen) for n, (off, gen) in self.pending.items()}
        entries[number] = (1, offset, 0)
        for n, (stream, index) in (compressed or {}).items():
            entries[n] = (2, stream, index)
        if with_free_head:
            entries[0] = (0, 0, 65535)
        if self.last_xref is not None:
            trailer += b" /Prev %d" % self.last_xref
        self.write_xref_stream(number, entries, trailer, widths, predictor)
        self.out += b"startxref\n%d\n%%%%EOF\n" % offset
        self.pending = {}
        self.last_xref = offset

    def write_xref_stream(self, number, entries, trailer, widths=(1, 2, 2), predictor=True):
        """Escribe el objeto xref stream (sin startxref). Devuelve su offset."""
        offset = len(self.out)
        numbers = sorted(entries)
        index = b" ".join(b"%d %d" % (run[0], len(run)) for run in runs_of(numbers))
        rows = []
        for n in numbers:
            kind, second, third = entries[n]
            assert widths[0] or kind == 1, "sin campo de tipo solo cabe el tipo 1"
            row = kind.to_bytes(widths[0], "big") if widths[0] else b""
            rows.append(row + second.to_bytes(widths[1], "big") + third.to_bytes(widths[2], "big"))
        if predictor:
            data = zlib_compress(png_up(rows))
            parms = b" /DecodeParms << /Predictor 12 /Columns %d >>" % sum(widths)
        else:
            data, parms = zlib_compress(b"".join(rows)), b""
        dictionary = b"<< /Type /XRef %s /W [%d %d %d] /Index [%s] /Filter /FlateDecode%s /Length %d >>" % (
            trailer, *widths, index, parms, len(data))
        self.out += b"%d 0 obj\n" % number + dictionary + b"\nstream\n" + data + b"\nendstream\nendobj\n"
        return offset

    def save(self, name):
        (HERE / name).write_bytes(self.junk + bytes(self.out))

    def break_startxref(self):
        """Hace que el último startxref apunte fuera del archivo."""
        at = self.out.rindex(b"startxref\n")
        self.out = self.out[:at] + b"startxref\n99999999\n%%EOF\n"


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

    # PDF 1.5 con xref stream (Flate + PNG Up) y object stream; después, una
    # actualización incremental con otro xref stream sin predictor, /W [0 2 1]
    # e /Index disperso.
    w = Writer(version=b"1.5")
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    w.obj(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    )
    w.stream(4, CONTENT)
    compressed = w.objstm(6, {
        5: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        7: b"<< /Title (Xref stream) >>",
    })
    w.xref_stream(8, b"/Size 9 /Root 1 0 R /Info 7 0 R", compressed)
    w.stream(4, b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET")
    w.xref_stream(9, b"/Size 10 /Root 1 0 R /Info 7 0 R", widths=(0, 2, 1),
                  with_free_head=False, predictor=False)
    w.save("xref-stream.pdf")

    # Híbrido (§7.5.8.4): tabla clásica más un xref stream en /XRefStm con
    # lo que un lector antiguo no debe ver: el objeto 6 (sin entrada en la
    # tabla) y el 7, comprimido (libre en la tabla).
    w = Writer(version=b"1.5")
    one_page(w)
    w.obj(6, b"<< /Producer (pdfu fixtures) >>")
    hidden = {6: (1, *w.pending.pop(6))}
    for n, (stream, index) in w.objstm(8, {7: b"<< /Title (Hibrido) >>"}).items():
        hidden[n] = (2, stream, index)
    stm = w.write_xref_stream(9, hidden, b"/Size 10")
    w.xref(b"/Size 10 /Root 1 0 R /Info 7 0 R /XRefStm %d" % stm, free=[7])
    w.save("hybrid.pdf")

    # Object streams con casos límite; ver README.md.
    w = Writer(version=b"1.5")
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    w.obj(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    )
    w.stream(4, CONTENT)
    compressed = w.objstm(6, {
        5: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        7: b"<< /Title (v1) >>",
        10: b"[1 2 3 0 R]",
        11: b"42",
        14: b"(con indice incorrecto)",
    })
    # El objeto 14 está en la posición 4, pero la xref dice 0.
    compressed[14] = (6, 0)
    # /DecodeParms apunta a un objeto de dentro del propio stream: ciclo.
    compressed.update(w.objstm(12, {13: b"<< >>"}, extra=b" /DecodeParms 13 0 R"))
    w.xref_stream(8, b"/Size 15 /Root 1 0 R /Info 7 0 R", compressed)
    # Actualización: el objeto 7 deja el object stream y pasa a ser normal.
    w.obj(7, b"<< /Title (v2) >>")
    w.xref_stream(9, b"/Size 15 /Root 1 0 R /Info 7 0 R", with_free_head=False)
    w.save("object-streams.pdf")

    # --- Recuperación: archivos dañados (ver README.md) ---

    # Sin xref, sin trailer y sin startxref: solo objetos.
    w = Writer()
    one_page(w)
    w.out += b"%%EOF\n"
    w.save("no-xref.pdf")

    # Actualización incremental con el último startxref fuera del archivo.
    w = Writer()
    one_page(w)
    w.xref(b"/Size 6 /Root 1 0 R")
    w.stream(4, b"BT /F1 24 Tf 72 720 Td (Editado) Tj ET")
    w.obj(6, b"<< /Title (Incremental) >>")
    w.xref(b"/Size 7 /Root 1 0 R /Info 6 0 R", with_free_head=False)
    w.break_startxref()
    w.save("broken-incremental.pdf")

    # Xref legible pero con todos los offsets desplazados: se inserta una
    # línea tras la cabecera y solo se corrige startxref.
    w = Writer()
    one_page(w)
    w.xref(b"/Size 6 /Root 1 0 R")
    inserted = b"% linea insertada\n"
    at = len(b"%PDF-1.7\n" + BINARY_COMMENT)
    out = w.out[:at] + inserted + w.out[at:]
    xref_at = out.rindex(b"\nxref\n") + 1
    out = out[: out.rindex(b"startxref\n")] + b"startxref\n%d\n%%%%EOF\n" % xref_at
    (HERE / "shifted-offsets.pdf").write_bytes(bytes(out))

    # PDF moderno roto: catálogo dentro de un object stream, startxref fuera
    # del archivo y un xref stream sin /Root (solo aporta /Info).
    w = Writer(version=b"1.5")
    w.stream(4, CONTENT)
    compressed = w.objstm(6, {
        1: b"<< /Type /Catalog /Pages 2 0 R >>",
        2: b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        3: b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
           b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        5: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        8: b"<< /Title (Recuperado) >>",
    })
    w.xref_stream(7, b"/Size 9 /Info 8 0 R", compressed)
    w.break_startxref()
    w.save("broken-objstm.pdf")

    # Xref stream que declara el objeto 5 comprimido en un object stream (9)
    # que no existe, aunque el objeto está escrito suelto en el archivo.
    w = Writer(version=b"1.5")
    one_page(w)
    w.xref_stream(8, b"/Size 10 /Root 1 0 R", {5: (9, 0)})
    w.save("missing-objstm.pdf")

    # Xref legible cuya entrada del catálogo es incorrecta (generación 7):
    # /Root no lleva a un catálogo y hay que reconstruir.
    w = Writer()
    one_page(w)
    offset, _ = w.pending[1]
    w.pending[1] = (offset, 7)
    w.xref(b"/Size 6 /Root 1 0 R")
    w.save("bad-root-entry.pdf")

    # --- Árbol de páginas (M2; ver README.md) ---

    # Herencia en dos niveles: 4 páginas (3, 6, 7, 5) bajo la raíz 2 y el
    # nodo intermedio 4.
    w = Writer()
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 4 "
             b"/MediaBox [0 0 612 792] /Resources 10 0 R /Rotate 90 >>")
    w.obj(3, b"<< /Type /Page /Parent 2 0 R /Contents 12 0 R >>")
    w.obj(4, b"<< /Type /Pages /Parent 2 0 R /Kids [6 0 R 7 0 R] /Count 2 "
             b"/MediaBox [0 0 595 14 0 R] /Rotate 0 >>")
    w.obj(5, b"<< /Type /Page /Parent 2 0 R /Contents 12 0 R /Resources 11 0 R "
             b"/CropBox [-100 -100 300 400] /UserUnit 2 /Rotate 180 >>")
    w.obj(6, b"<< /Type /Page /Parent 4 0 R /Contents 12 0 R /CropBox [10 10 585 832] >>")
    w.obj(7, b"<< /Type /Page /Parent 4 0 R /Contents 12 0 R "
             b"/MediaBox [842 595 0 0] /Rotate -90 >>")
    w.obj(10, b"<< /Font << /F1 13 0 R >> >>")
    w.obj(11, b"<< /Font << /F1 13 0 R /F2 13 0 R >> >>")
    w.stream(12, CONTENT)
    w.obj(13, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    w.obj(14, b"842")
    w.xref(b"/Size 15 /Root 1 0 R", free=[8, 9])
    w.save("page-tree.pdf")

    # Árbol roto: hijos repetidos, ciclo, referencias a objetos inexistentes,
    # una página directa en /Kids, nodos sin /Type, valores inválidos y
    # /Count incorrecto. Quedan 4 páginas: 3, 4, la directa y 7.
    w = Writer()
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Count 42 /MediaBox [0 0 595 842] /Kids [3 0 R 3 0 R "
             b"2 0 R 4 0 R 99 0 R << /Type /Page /MediaBox [0 0 100 100] >> "
             b"5 0 R 6 0 R (no es un nodo)] >>")
    w.obj(3, b"<< /Type /Page /Parent 2 0 R >>")
    w.obj(4, b"<< /Parent 2 0 R /Rotate 45 /MediaBox [0 0 /x 10] >>")
    w.obj(5, b"<< /Type /Pages /Parent 2 0 R /Count 0 >>")
    w.obj(6, b"<< /Parent 2 0 R /Kids [7 0 R] /Count 1 >>")
    w.obj(7, b"<< /Type /Page /Parent 6 0 R /MediaBox [0 0 0 0] >>")
    w.xref(b"/Size 8 /Root 1 0 R")
    w.save("broken-page-tree.pdf")

    # Sin árbol utilizable (/Pages apunta a un objeto inexistente): las
    # páginas se buscan por /Type /Page y heredan por /Parent. La 5 es su
    # propio padre.
    w = Writer()
    w.obj(1, b"<< /Type /Catalog /Pages 9 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 "
             b"/MediaBox [0 0 595 842] /Rotate 90 >>")
    w.obj(3, b"<< /Type /Page /Parent 2 0 R >>")
    w.obj(4, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>")
    w.obj(5, b"<< /Type /Page /Parent 5 0 R >>")
    w.xref(b"/Size 6 /Root 1 0 R")
    w.save("no-page-tree.pdf")


if __name__ == "__main__":
    main()
