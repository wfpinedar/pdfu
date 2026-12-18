#!/usr/bin/env python3
"""Genera los PDFs de prueba de tests/fixtures/ de forma determinista.

Uso: python tests/fixtures/generate.py

Cada fixture ejercita un caso concreto del parser (ver README.md). Los offsets
de la xref se calculan aquí, así que no hay que editar los PDF a mano.
"""

import base64
import hashlib
import struct
import subprocess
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
METADATA = b'<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"/><?xpacket end="r"?>'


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

    def objstm(self, number, objects, extra=b"", encryption=None):
        """Object stream con `objects` (número -> cuerpo), cifrado con
        `encryption` si se indica.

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
        data = zlib_compress(head + body)
        if encryption is not None:
            data = encryption.data(number, data)
        self.stream(number, data, extra=extra)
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


# --- Cifrado (Standard Security Handler, §7.6.4) ---
#
# Implementación de referencia independiente de la de pdfu-syntax: RC4 en
# Python, MD5/SHA-2 de hashlib y AES de OpenSSL. Cifra, mientras que pdfu
# descifra: si ambas siguen la norma, los fixtures se abren.

PAD = bytes.fromhex(
    "28BF4E5E4E758A4164004E56FFFA0108" "2E2E00B6D0683E802F0CA9FE6453697A")
FILE_ID = hashlib.md5(b"pdfu fixtures").digest()


def deterministic_bytes(label, n):
    """Bytes «aleatorios» fijos (sales, IVs) para que la salida no cambie."""
    return hashlib.sha256(label).digest()[:n]


def rc4(key, data):
    s = list(range(256))
    j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) % 256
        s[i], s[j] = s[j], s[i]
    out, i, j = bytearray(), 0, 0
    for byte in data:
        i = (i + 1) % 256
        j = (j + s[i]) % 256
        s[i], s[j] = s[j], s[i]
        out.append(byte ^ s[(s[i] + s[j]) % 256])
    return bytes(out)


def openssl_aes(mode, key, data, iv=None, pad=False):
    """AES con OpenSSL (`mode`: cbc o ecb), cifrando."""
    cipher = "-aes-%d-%s" % (len(key) * 8, mode)
    command = ["openssl", "enc", cipher, "-K", key.hex()]
    if iv is not None:
        command += ["-iv", iv.hex()]
    if not pad:
        command.append("-nopad")
    return subprocess.run(command, input=data, capture_output=True, check=True).stdout


def padded(password):
    return (password + PAD)[:32]


def rc4_rounds(key, data, rounds):
    """RC4 con la clave y, en cada ronda i, con la clave XOR i (algoritmos 3 y 5)."""
    for i in rounds:
        data = rc4(bytes(b ^ i for b in key), data)
    return data


class Encryption:
    """Parámetros de cifrado de un fixture y cifrado de sus strings y streams.

    `revision` 2 a 4 usan RC4 o AES-128 (`aes`); 5 y 6, AES-256. La
    contraseña de usuario y la de propietario son bytes (UTF-8 en R5/R6).
    """

    def __init__(self, revision, user, owner, key_bits=128, aes=False,
                 permissions=-3904, encrypt_metadata=True, label=b"",
                 attachments_only=False):
        self.revision, self.aes = revision, aes or revision >= 5
        self.attachments_only = attachments_only
        self.permissions, self.encrypt_metadata = permissions, encrypt_metadata
        self.label = label
        p = struct.pack("<i", permissions)
        if revision >= 5:
            self.key = deterministic_bytes(label + b"file key", 32)
            self.u, self.ue = self.r6_entry(user, b"user", b"")
            self.o, self.oe = self.r6_entry(owner, b"owner", self.u)
            perms = p + b"\xff\xff\xff\xff" + (b"T" if encrypt_metadata else b"F") + b"adb"
            self.perms = openssl_aes("ecb", self.key, perms + deterministic_bytes(label + b"perms", 4))
            return

        n = 5 if revision == 2 else key_bits // 8
        # Algoritmo 3: O a partir de las dos contraseñas.
        digest = hashlib.md5(padded(owner or user)).digest()
        if revision >= 3:
            for _ in range(50):
                digest = hashlib.md5(digest).digest()
        owner_key = digest[:n]
        if revision == 2:
            self.o = rc4(owner_key, padded(user))
        else:
            self.o = rc4_rounds(owner_key, padded(user), range(20))
        # Algoritmo 2: clave del archivo.
        data = padded(user) + self.o + p + FILE_ID
        if revision >= 4 and not encrypt_metadata:
            data += b"\xff\xff\xff\xff"
        digest = hashlib.md5(data).digest()
        if revision >= 3:
            for _ in range(50):
                digest = hashlib.md5(digest[:n]).digest()
        self.key = digest[:n]
        # Algoritmos 4 y 5: U.
        if revision == 2:
            self.u = rc4(self.key, PAD)
        else:
            check = rc4_rounds(self.key, hashlib.md5(PAD + FILE_ID).digest(), range(20))
            self.u = check + deterministic_bytes(label + b"u padding", 16)

    def hash(self, password, salt, udata):
        """Hash de contraseñas: SHA-256 en R5 (obsoleto) y algoritmo 2.B en R6."""
        if self.revision == 5:
            return hashlib.sha256(password + salt + udata).digest()
        return r6_hash(password, salt, udata)

    def r6_entry(self, password, who, udata):
        """Algoritmos 8 y 9: U y UE (u O y OE) para `password`."""
        validation = deterministic_bytes(self.label + who + b" validation salt", 8)
        key_salt = deterministic_bytes(self.label + who + b" key salt", 8)
        entry = self.hash(password, validation, udata) + validation + key_salt
        wrapped = openssl_aes("cbc", self.hash(password, key_salt, udata), self.key, iv=bytes(16))
        return entry, wrapped

    def dictionary(self):
        """Diccionario /Encrypt (sin << >>)."""
        p = b"/P %d" % self.permissions
        o_u = b"/O <%s> /U <%s>" % (self.o.hex().encode(), self.u.hex().encode())
        metadata = b"" if self.encrypt_metadata else b" /EncryptMetadata false"
        if self.revision >= 5:
            if self.attachments_only:
                filters = b"/AuthEvent /EFOpen /CFM /AESV3", b"/StmF /Identity /StrF /Identity /EFF /StdCF"
            else:
                filters = b"/AuthEvent /DocOpen /CFM /AESV3", b"/StmF /StdCF /StrF /StdCF"
            return (b"/Filter /Standard /V 5 /R %d /Length 256 %s %s /OE <%s> /UE <%s> /Perms <%s> "
                    b"/CF << /StdCF << %s /Length 32 >> >> %s%s" % (
                        self.revision, o_u, p, self.oe.hex().encode(), self.ue.hex().encode(),
                        self.perms.hex().encode(), filters[0], filters[1], metadata))
        if self.revision == 4:
            method = b"/AESV2" if self.aes else b"/V2"
            return (b"/Filter /Standard /V 4 /R 4 /Length 128 %s %s "
                    b"/CF << /StdCF << /CFM %s /AuthEvent /DocOpen /Length 16 >> >> "
                    b"/StmF /StdCF /StrF /StdCF%s" % (o_u, p, method, metadata))
        version = 1 if self.revision == 2 else 2
        return b"/Filter /Standard /V %d /R %d /Length %d %s %s" % (
            version, self.revision, len(self.key) * 8, o_u, p)

    def object_key(self, number, generation=0):
        """Algoritmo 1: clave de un objeto (la del archivo en AES-256)."""
        if self.revision >= 5:
            return self.key
        data = self.key + number.to_bytes(4, "little")[:3] + generation.to_bytes(2, "little")
        if self.aes:
            data += b"sAlT"
        return hashlib.md5(data).digest()[: min(len(self.key) + 5, 16)]

    def data(self, number, plain):
        """Cifra datos del objeto `number`: RC4, o AES-CBC con IV delante y
        relleno PKCS#7."""
        key = self.object_key(number)
        if not self.aes:
            return rc4(key, plain)
        iv = deterministic_bytes(self.label + b"iv %d " % number + plain, 16)
        return iv + openssl_aes("cbc", key, plain, iv=iv, pad=True)

    def string(self, number, plain):
        """String cifrado del objeto `number`, en hexadecimal."""
        return b"<" + self.data(number, plain).hex().encode() + b">"


def r6_hash(password, salt, udata):
    """Algoritmo 2.B (hash de contraseñas de R6)."""
    k = hashlib.sha256(password + salt + udata).digest()
    i = 0
    while True:
        k1 = (password + k + udata) * 64
        e = openssl_aes("cbc", k[:16], k1, iv=k[16:32])
        k = [hashlib.sha256, hashlib.sha384, hashlib.sha512][sum(e[:16]) % 3](e).digest()
        i += 1
        if i >= 64 and e[-1] <= i - 32:
            return k[:32]


def encrypted_one_page(enc, version=b"1.7"):
    """Una página con contenido cifrado y /Info con un string cifrado."""
    w = Writer(version=version)
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    w.obj(3, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
             b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>")
    w.stream(4, enc.data(4, CONTENT))
    w.obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    w.obj(6, b"<< /Title " + enc.string(6, b"Secreto") + b" >>")
    w.obj(7, b"<< " + enc.dictionary() + b" >>")
    return w


def file_id():
    return b"/ID [<%s> <%s>]" % (FILE_ID.hex().encode(), FILE_ID.hex().encode())


def xmp_packet(title, creators, description=None, subjects=(), producer=None,
               creator_tool=None, create_date=None, modify_date=None, pdfa=None):
    """Paquete XMP con las propiedades dadas, en las formas habituales:
    contenedores RDF, elementos simples y atributos abreviados."""
    def items(container, values, lang=False):
        attr = ' xml:lang="x-default"' if lang else ""
        lis = "".join(f"<rdf:li{attr}>{v}</rdf:li>" for v in values)
        return f"<rdf:{container}>{lis}</rdf:{container}>"

    dc = f"<dc:title>{items('Alt', [title], lang=True)}</dc:title>"
    dc += f"<dc:creator>{items('Seq', creators)}</dc:creator>"
    if description:
        dc += f"<dc:description>{items('Alt', [description], lang=True)}</dc:description>"
    if subjects:
        dc += f"<dc:subject>{items('Bag', subjects)}</dc:subject>"
    attributes = f' pdf:Producer="{producer}"' if producer else ""
    xmp = f"<xmp:CreatorTool>{creator_tool}</xmp:CreatorTool>" if creator_tool else ""
    if create_date:
        xmp += f"<xmp:CreateDate>{create_date}</xmp:CreateDate>"
    if modify_date:
        attributes += f' xmp:ModifyDate="{modify_date}"'
    pdfaid = ""
    if pdfa:
        pdfaid = ('<rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">'
                  f"<pdfaid:part>{pdfa[0]}</pdfaid:part>"
                  f"<pdfaid:conformance>{pdfa[1]}</pdfaid:conformance></rdf:Description>")
    text = (
        '<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>\n'
        '<x:xmpmeta xmlns:x="adobe:ns:meta/">'
        '<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">'
        '<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">'
        f"{dc}</rdf:Description>"
        '<rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" '
        f'xmlns:pdf="http://ns.adobe.com/pdf/1.3/"{attributes}>{xmp}</rdf:Description>'
        f"{pdfaid}</rdf:RDF></x:xmpmeta>\n" + " " * 200 + '\n<?xpacket end="w"?>'
    )
    return text.encode("utf-8")


def utf16_text(text):
    """String de texto UTF-16BE con BOM, en hexadecimal."""
    return b"<" + ("﻿" + text).encode("utf-16-be").hex().encode() + b">"


def one_page(writer, content_length=None, length_object=False, metadata=None,
             catalog_extra=b""):
    """Catálogo, árbol de una página, contenido y fuente (objetos 1 a 5);
    `metadata` es el número del stream XMP del catálogo, si lo hay, y
    `catalog_extra`, más entradas para el catálogo."""
    entry = b"" if metadata is None else b" /Metadata %d 0 R" % metadata
    writer.obj(1, b"<< /Type /Catalog /Pages 2 0 R" + entry + catalog_extra + b" >>")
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

    # Xref legible que da por libre el árbol de páginas (2), aunque está
    # escrito en el archivo: el catálogo existe pero no lleva a sus páginas.
    w = Writer()
    one_page(w)
    del w.pending[2]
    w.xref(b"/Size 6 /Root 1 0 R", free=(2,))
    w.save("missing-pages-entry.pdf")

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

    # /Kids que apunta a un solo nodo en lugar de a un array: un nodo
    # intermedio (2 -> 3) y una hoja (5 -> 6), como poppler-937-0-fuzzed.
    w = Writer()
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids 3 0 R /Count 2 /MediaBox [0 0 595 842] >>")
    w.obj(3, b"<< /Type /Pages /Parent 2 0 R /Kids [4 0 R 5 0 R] /Count 2 >>")
    w.obj(4, b"<< /Type /Page /Parent 3 0 R >>")
    w.obj(5, b"<< /Type /Pages /Parent 3 0 R /Kids 6 0 R /Count 1 /Rotate 90 >>")
    w.obj(6, b"<< /Type /Page /Parent 5 0 R >>")
    w.xref(b"/Size 7 /Root 1 0 R")
    w.save("single-kid-page-tree.pdf")

    # --- Cifrado (M2; ver README.md) ---

    # RC4 de 40 bits (R2) con contraseña de usuario vacía.
    enc = Encryption(2, b"", b"propietario", label=b"rc4-40")
    w = encrypted_one_page(enc, version=b"1.3")
    w.xref(b"/Size 8 /Root 1 0 R /Info 6 0 R /Encrypt 7 0 R " + file_id())
    w.save("encrypted-rc4-40.pdf")

    # RC4 de 128 bits (R3) con contraseñas de usuario y de propietario;
    # permite imprimir (bit 3) y copiar (bit 5).
    enc = Encryption(3, b"usuario", b"propietario", permissions=-3884, label=b"rc4-128")
    w = encrypted_one_page(enc, version=b"1.4")
    w.xref(b"/Size 8 /Root 1 0 R /Info 6 0 R /Encrypt 7 0 R " + file_id())
    w.save("encrypted-rc4-128.pdf")

    # AES-128 (R4) con filtros de cifrado, metadatos sin cifrar y el
    # catálogo dentro de un object stream cifrado. El stream 9 lleva el filtro
    # /Crypt identidad: sus datos van en claro.
    enc = Encryption(4, b"", b"propietario", aes=True, encrypt_metadata=False, label=b"aes-128")
    w = Writer(version=b"1.6")
    w.stream(4, enc.data(4, CONTENT))
    w.stream(8, METADATA, extra=b" /Type /Metadata /Subtype /XML")
    w.stream(9, b"en claro", extra=b" /Filter [/Crypt] /DecodeParms [<< /Name /Identity >>]")
    w.obj(10, b"<< " + enc.dictionary() + b" >>")
    w.obj(11, b"<< /Title " + enc.string(11, b"Secreto") + b" >>")
    compressed = w.objstm(6, {
        1: b"<< /Type /Catalog /Pages 2 0 R /Metadata 8 0 R >>",
        2: b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        3: b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
           b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        5: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        # Los strings de un object stream no se cifran por separado.
        7: b"<< /Subject (Dentro del object stream) >>",
    }, encryption=enc)
    w.xref_stream(12, b"/Size 13 /Root 1 0 R /Info 11 0 R /Encrypt 10 0 R " + file_id(),
                  compressed)
    w.save("encrypted-aes-128.pdf")

    # AES-256 (R6) con contraseña de usuario vacía.
    enc = Encryption(6, b"", b"propietario", label=b"aes-256")
    w = encrypted_one_page(enc, version=b"2.0")
    w.xref(b"/Size 8 /Root 1 0 R /Info 6 0 R /Encrypt 7 0 R " + file_id())
    w.save("encrypted-aes-256.pdf")

    # AES-256 (R6) con contraseña de usuario no ASCII.
    enc = Encryption(6, "contraseña".encode(), b"propietario", label=b"aes-256-password")
    w = encrypted_one_page(enc, version=b"2.0")
    w.xref(b"/Size 8 /Root 1 0 R /Info 6 0 R /Encrypt 7 0 R " + file_id())
    w.save("encrypted-aes-256-password.pdf")

    # AES-256 (R6) solo para los archivos adjuntos (/EFF, /AuthEvent
    # /EFOpen): el documento se lee sin contraseña; el adjunto (7) necesita
    # «adjunto».
    enc = Encryption(6, b"adjunto", b"propietario", label=b"attachment", attachments_only=True)
    w = Writer(version=b"2.0")
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names "
             b"[(nota.txt) 6 0 R] >> >> >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    w.obj(3, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
             b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>")
    w.stream(4, CONTENT)
    w.obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    w.obj(6, b"<< /Type /Filespec /F (nota.txt) /UF (nota.txt) /EF << /F 7 0 R >> >>")
    w.stream(7, enc.data(7, b"Adjunto secreto"), extra=b" /Type /EmbeddedFile")
    w.obj(8, b"<< " + enc.dictionary() + b" >>")
    w.xref(b"/Size 9 /Root 1 0 R /Encrypt 8 0 R " + file_id())
    w.save("encrypted-attachment.pdf")

    # --- Metadatos (M2; ver README.md) ---

    # Diccionario de información con las tres codificaciones de texto, un
    # valor indirecto, fechas, /Trapped y una entrada propia; el XMP trae
    # otro título, que no debe ganar al del Info.
    w = Writer()
    one_page(w, metadata=8)
    w.obj(6, b"<< /Title 7 0 R /Author (Ana P\xe9rez \x84 \x95ukasz) "
             b"/Subject <" + ("﻿Metadatos de prueba ✓".encode()).hex().encode() + b"> "
             b"/Keywords (pdf, rust) /Creator (Editor de pruebas) /Producer (pdfu fixtures) "
             b"/CreationDate (D:20261217103000-05'00') /ModDate (D:20261218) "
             b"/Trapped /False /Proyecto (pdfu) /Vacio () >>")
    w.obj(7, b"<" + ("﻿Título — ñandú".encode("utf-16-be")).hex().encode() + b">")
    w.stream(8, xmp_packet(title="Título XMP", creators=["Otra persona"]),
             extra=b" /Type /Metadata /Subtype /XML")
    w.xref(b"/Size 9 /Root 1 0 R /Info 6 0 R")
    w.save("metadata.pdf")

    # PDF 2.0 con los metadatos en XMP (comprimido, con relleno) y un Info
    # con solo una fecha ilegible: todo sale del XMP.
    w = Writer(version=b"2.0")
    one_page(w, metadata=8)
    w.obj(6, b"<< /CreationDate (ayer) >>")
    packet = xmp_packet(title="Solo XMP", creators=["Ana", "Luis"], description="Resumen",
                        subjects=["pdf", "rust"], producer="pdfu fixtures",
                        creator_tool="Editor", create_date="2026-12-17T10:30:00Z",
                        modify_date="2026-12-18T08:00:00+01:00", pdfa=("2", "B"))
    w.stream(8, zlib_compress(packet), extra=b" /Type /Metadata /Subtype /XML /Filter /FlateDecode")
    w.xref(b"/Size 9 /Root 1 0 R /Info 6 0 R")
    w.save("xmp-metadata.pdf")

    # XMP que no es XML válido (prefijo sin declarar, como en el corpus): el
    # documento y su diccionario de información se leen igual.
    w = Writer()
    one_page(w, metadata=8)
    w.obj(6, b"<< /Title (Con XMP roto) >>")
    w.stream(8, b'<x:xmpmeta xmlns:x="adobe:ns:meta/"><dc:title>Roto</dc:title></x:xmpmeta>',
             extra=b" /Type /Metadata /Subtype /XML")
    w.xref(b"/Size 9 /Root 1 0 R /Info 6 0 R")
    w.save("broken-xmp.pdf")

    # --- Marcadores y destinos (M2; ver README.md) ---

    # Cuatro páginas (3, 6, 7, 8); marcadores con cada forma de destino y
    # de acción, destinos con nombre en un árbol de nombres con /Kids y en
    # el diccionario /Dests de PDF 1.1.
    w = Writer()
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R /PageMode /UseOutlines /Outlines 20 0 R "
             b"/Names << /Dests 30 0 R >> /Dests 35 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [3 0 R 6 0 R 7 0 R 8 0 R] /Count 4 "
             b"/MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> >>")
    for number in (3, 6, 7, 8):
        w.obj(number, b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>")
    w.stream(4, CONTENT)
    w.obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    w.obj(20, b"<< /Type /Outlines /First 21 0 R /Last 28 0 R /Count 6 >>")
    w.obj(21, b"<< /Title " + utf16_text("Capítulo 1") + b" /Parent 20 0 R /Next 24 0 R "
              b"/First 22 0 R /Last 23 0 R /Count 2 /Dest [3 0 R /Fit] /C [1 0 0] /F 2 >>")
    w.obj(22, b"<< /Title (Secci\xf3n 1.1) /Parent 21 0 R /Next 23 0 R /Dest (sec11) >>")
    w.obj(23, b"<< /Title (Secci\xf3n 1.2) /Parent 21 0 R /Prev 22 0 R "
              b"/A << /S /GoTo /D /viejo >> >>")
    w.obj(24, b"<< /Title (Cap\xedtulo 2) /Parent 20 0 R /Prev 21 0 R /Next 27 0 R "
              b"/First 25 0 R /Last 26 0 R /Count -2 /F 1 "
              b"/A << /S /GoTo /D [8 0 R /FitR 10 20 300 400] >> >>")
    w.obj(25, b"<< /Title (Sitio web) /Parent 24 0 R /Next 26 0 R "
              b"/A << /S /URI /URI (https://example.org/pdfu) >> >>")
    w.obj(26, b"<< /Title (Otro documento) /Parent 24 0 R /Prev 25 0 R "
              b"/A << /S /GoToR /F (anexo.pdf) /D [0 /Fit] /NewWindow true >> >>")
    w.obj(27, b"<< /Title (Destino roto) /Parent 20 0 R /Prev 24 0 R /Next 28 0 R "
              b"/Dest (no-existe) >>")
    w.obj(28, b"<< /Title (Siguiente p\xe1gina) /Parent 20 0 R /Prev 27 0 R "
              b"/A << /S /Named /N /NextPage >> >>")
    w.obj(30, b"<< /Kids [31 0 R 32 0 R] >>")
    w.obj(31, b"<< /Limits [(cap2) (inicio)] "
              b"/Names [(cap2) 33 0 R (inicio) [3 0 R /XYZ null null 0]] >>")
    w.obj(32, b"<< /Limits [(sec11) (zz-roto)] "
              b"/Names [(sec11) << /D [6 0 R /XYZ 72 700 0] >> (zz-roto) [99 0 R /Fit]] >>")
    w.obj(33, b"[8 0 R /FitB]")
    # «inicio» está también en el árbol, que tiene prioridad.
    w.obj(35, b"<< /viejo [7 0 R /FitH 500] /inicio [6 0 R /Fit] >>")
    w.xref(b"/Size 36 /Root 1 0 R")
    w.save("outline.pdf")

    # Marcadores dañados: un /Next que vuelve al principio, un /First que
    # apunta a un antecesor, un /Next a un objeto que no existe y 70 niveles
    # de anidamiento (pdfu lee 64).
    w = Writer()
    one_page(w, catalog_extra=b" /Outlines 20 0 R")
    w.obj(20, b"<< /Type /Outlines /First 21 0 R >>")
    w.obj(21, b"<< /Title (Ciclo) /Next 22 0 R /First 23 0 R /Dest [3 0 R] >>")
    w.obj(22, b"<< /Title (Vuelve) /Next 21 0 R /First 24 0 R >>")
    w.obj(23, b"<< /Title (Antecesor) /First 21 0 R /Next 99 0 R >>")
    w.obj(24, b"<< /Title (Profundo 1) /First 25 0 R >>")
    for level in range(2, 71):
        number = 23 + level
        child = b" /First %d 0 R" % (number + 1) if level < 70 else b""
        w.obj(number, b"<< /Title (Profundo %d)%s >>" % (level, child))
    w.xref(b"/Size 94 /Root 1 0 R")
    w.save("broken-outline.pdf")

    # Etiquetas de página en 36 páginas (objetos 10 a 45), con el árbol de
    # números repartido en dos hojas y desordenado. Rangos: i–ii (romanos),
    # «Cap. 5»–«Cap. 6» (con /St), «Anexo ñ-a» … «-z», «-aa», «-bb» (letras
    # que se repiten, prefijo UTF-16), «Portada» (sin /S), MCMXCIX (/St 1999),
    # «1» (/St 0, inválido) y «Z-» (/S desconocido). Entradas inválidas: el
    # 2 repetido, 99 (no hay tantas páginas), -1, una clave de texto y un
    # valor que no es un diccionario.
    w = Writer()
    pages = range(10, 46)
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R /PageLabels 50 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [" + b" ".join(b"%d 0 R" % n for n in pages)
             + b"] /Count %d /MediaBox [0 0 595 842] >>" % len(pages))
    for number in pages:
        w.obj(number, b"<< /Type /Page /Parent 2 0 R >>")
    w.obj(50, b"<< /Kids [51 0 R 52 0 R] >>")
    w.obj(51, b"<< /Limits [0 2] /Nums [0 << /Type /PageLabel /S /r >> 2 53 0 R] >>")
    w.obj(52, b"<< /Nums [33 << /S /R /St 1999 >> 4 << /S /a /P " + utf16_text("Anexo ñ-")
              + b" >> 32 << /P (Portada) >> 34 << /S /D /St 0 >> 35 << /S /Z /P (Z-) >> "
              b"2 << /S /R >> 99 << /S /D >> -1 << /S /D >> (5) << /S /D >> 6 /NoEsDiccionario] >>")
    w.obj(53, b"<< /S /D /St 5 /P (Cap. ) >>")
    w.xref(b"/Size 54 /Root 1 0 R")
    w.save("page-labels.pdf")

    # Pruebas visuales del renderizador (imágenes de referencia en
    # crates/pdfu-render/tests/references/). Páginas pequeñas con un dibujo
    # asimétrico, para que un giro o un desplazamiento se note:
    #   10: formas, curva, transparencia (/ca 0.5), texto Helvetica e imagen
    #       en línea de 2 × 2 píxeles; 200 × 200.
    #   11: /Rotate 90 sobre un MediaBox de 200 × 100 (se ve de 100 × 200).
    #   12: CropBox [50 50 250 150] dentro de un MediaBox de 300 × 300, que
    #       pinta cuatro cuadrantes de colores y una marca en (60, 60).
    #   13: /UserUnit 2 sobre un MediaBox de 100 × 50 (mide 200 × 100).
    #   14: MediaBox sin área: el modelo la sustituye por Letter, pero hayro
    #       recorta el dibujo a esa caja vacía.
    w = Writer()
    pages = range(10, 15)
    w.obj(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    w.obj(2, b"<< /Type /Pages /Kids [" + b" ".join(b"%d 0 R" % n for n in pages)
             + b"] /Count %d /Resources << /Font << /F1 5 0 R >> "
             b"/ExtGState << /GS1 6 0 R >> >> >>" % len(pages))
    w.obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    w.obj(6, b"<< /Type /ExtGState /ca 0.5 >>")
    marker = b"0 g 0 0 20 20 re f 1 0 0 rg 0 80 20 20 re f "
    boxes = {
        10: b"/MediaBox [0 0 200 200]",
        11: b"/MediaBox [0 0 200 100] /Rotate 90",
        12: b"/MediaBox [0 0 300 300] /CropBox [50 50 250 150]",
        13: b"/MediaBox [0 0 100 50] /UserUnit 2",
        14: b"/MediaBox [0 0 0 0]",
    }
    contents = {
        10: b"0.9 0.1 0.1 rg 20 120 60 60 re f "
            b"0 0 1 RG 4 w 100 150 m 140 190 180 110 180 150 c S "
            b"q /GS1 gs 0 0.6 0 rg 50 90 100 60 re f Q "
            b"BT /F1 28 Tf 0 g 20 30 Td (pdfu) Tj ET "
            b"q 60 0 0 60 120 20 cm BI /W 2 /H 2 /CS /RGB /BPC 8 ID "
            b"\xff\x00\x00\x00\xff\x00\x00\x00\xff\xff\xff\x00 EI Q",
        11: marker + b"0 0 1 rg 100 40 80 20 re f",
        12: b"1 0 0 rg 0 0 150 150 re f 0 0.6 0 rg 150 0 150 150 re f "
            b"0 0 1 rg 0 150 150 150 re f 1 1 0 rg 150 150 150 150 re f "
            b"0 g 55 55 10 10 re f",
        13: marker + b"0 0 1 rg 50 10 40 30 re f",
        14: b"BT /F1 24 Tf 72 720 Td (Sin caja) Tj ET",
    }
    for number in pages:
        w.obj(number, b"<< /Type /Page /Parent 2 0 R " + boxes[number]
                 + b" /Contents %d 0 R >>" % (number + 10))
        w.stream(number + 10, contents[number])
    w.xref(b"/Size 25 /Root 1 0 R")
    w.save("render.pdf")

    # Manejador de seguridad que pdfu no soporta (certificados).
    w = Writer()
    one_page(w)
    w.obj(6, b"<< /Filter /Adobe.PubSec /SubFilter /adbe.pkcs7.s5 /V 4 /R 4 >>")
    w.xref(b"/Size 7 /Root 1 0 R /Encrypt 6 0 R " + file_id())
    w.save("encrypted-unsupported.pdf")


if __name__ == "__main__":
    main()
