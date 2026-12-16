#!/usr/bin/env python3
"""Genera los PDFs de prueba de tests/fixtures/ de forma determinista.

Uso: python tests/fixtures/generate.py

Cada fixture ejercita un caso concreto del parser (ver README.md). Los offsets
de la xref se calculan aquí, así que no hay que editar los PDF a mano.
"""

from pathlib import Path

HERE = Path(__file__).resolve().parent
BINARY_COMMENT = b"%\xe2\xe3\xcf\xd3\n"
CONTENT = b"BT /F1 24 Tf 72 720 Td (Hola, pdfu) Tj ET"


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


if __name__ == "__main__":
    main()
