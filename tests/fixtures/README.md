# Fixtures de prueba

PDFs pequeños, versionados en git y compartidos por todos los crates. **No se
editan a mano**: los genera [`generate.py`](generate.py), que calcula los
offsets de la xref (`.gitattributes` marca los PDF como binarios).

```sh
python tests/fixtures/generate.py   # regenera todos los PDF
```

Los PDF sin compresión salen idénticos byte a byte. Los que usan zlib
pueden cambiar si cambia la versión de zlib de Python (siguen siendo
válidos): los versionados en git son la referencia.

| Archivo | Caso que ejercita |
|---|---|
| `minimal.pdf` | PDF 1.7 válido más simple: 1 página tamaño Letter con texto, xref clásica |
| `incremental.pdf` | Actualización incremental: segunda xref con `/Prev`; el objeto 4 cambia y se añade `/Info` |
| `indirect-length.pdf` | `/Length` del stream como referencia indirecta (`6 0 R`) |
| `wrong-length.pdf` | `/Length` incorrecto (9999): se recupera buscando `endstream` |
| `junk-before-header.pdf` | Basura antes de `%PDF-`; offsets relativos a la cabecera |
| `filters.pdf` | Un stream por filtro: Flate (4), Flate + PNG Up (6), LZW (7), ASCIIHex (8), ASCII85 (9), RunLength (10), ASCII85 + Flate (11), Flate + DCT sin decodificar (12), `/DecodeParms` indirecto (13 → 14), filtro desconocido (15) y LZW con `/EarlyChange 0` (16) |
| `xref-stream.pdf` | PDF 1.5 con xref stream (Flate + PNG Up, `/W [1 2 2]`) y object stream (6, con los objetos 5 y 7); actualización incremental con otro xref stream sin predictor, `/W [0 2 1]` e `/Index [4 1 9 1]` |
| `hybrid.pdf` | Híbrido: tabla clásica con `/XRefStm`; el stream oculto define el objeto 6 (ausente de la tabla) y el 7, comprimido en el object stream 8 (libre en la tabla) |
| `object-streams.pdf` | Object stream 6 con un diccionario (5), un array (10), un entero (11) y un string con índice incorrecto en la xref (14); el objeto 7 sale del stream en una actualización incremental; el object stream 12 tiene `/DecodeParms 13 0 R`, un objeto de dentro de sí mismo (ciclo) |
| `no-xref.pdf` | Solo objetos: sin xref, trailer ni `startxref`. Se reconstruye y `/Root` se busca entre los objetos |
| `broken-incremental.pdf` | `incremental.pdf` con el último `startxref` fuera del archivo: al reconstruir ganan las definiciones más recientes |
| `shifted-offsets.pdf` | Xref legible con todos los offsets desplazados 18 bytes (línea insertada tras la cabecera): cada objeto se busca escaneando |
| `broken-objstm.pdf` | PDF 1.5 con el catálogo dentro de un object stream, `startxref` fuera del archivo y un xref stream sin `/Root` (solo `/Info`) |
| `missing-objstm.pdf` | PDF 1.5 cuyo xref stream declara el objeto 5 comprimido en un object stream (9) que no existe; el objeto está escrito suelto y se encuentra escaneando |
| `missing-pages-entry.pdf` | `minimal.pdf` con el árbol de páginas (2) libre en la xref aunque está escrito: el catálogo no lleva a sus páginas y se reconstruye |
| `bad-root-entry.pdf` | `minimal.pdf` con la entrada del catálogo en generación 7: la xref se lee, pero `/Root` no lleva a un catálogo y se reconstruye |
| `page-tree.pdf` | Árbol de páginas en dos niveles (páginas 3, 6, 7 y 5) con herencia y sustitución de `MediaBox` (con un elemento indirecto), `CropBox`, `Rotate` (también `-90`) y `Resources`; `CropBox` mayor que el `MediaBox`, esquinas al revés y `/UserUnit 2` |
| `broken-page-tree.pdf` | Árbol roto: hijo repetido, ciclo hacia la raíz, referencia a un objeto inexistente, página directa en `/Kids`, nodos sin `/Type`, `/Rotate 45`, `MediaBox` inválido o sin área y `/Count` incorrecto. Quedan 4 páginas |
| `single-kid-page-tree.pdf` | `/Kids` que apunta a un solo nodo en lugar de a un array: un nodo intermedio y una hoja que hereda `MediaBox` y `Rotate` |
| `no-page-tree.pdf` | `/Pages` apunta a un objeto inexistente: las páginas se buscan por `/Type /Page` y heredan por `/Parent` (una es su propio padre) |
| `encrypted-rc4-40.pdf` | Cifrado RC4 de 40 bits (V1, R2) con contraseña de usuario vacía y de propietario «propietario»; contenido (4) y `/Title` (6) cifrados |
| `encrypted-rc4-128.pdf` | RC4 de 128 bits (V2, R3) con contraseña de usuario «usuario» y de propietario «propietario»; permite imprimir y copiar (`/P -3884`) |
| `encrypted-aes-128.pdf` | AES-128 (V4, R4, `/AESV2`) con contraseña de usuario vacía, `/EncryptMetadata false` (metadatos 8 en claro) y un stream con `/Crypt` identidad (9); catálogo, páginas y fuente dentro de un object stream cifrado (6) y xref stream |
| `encrypted-aes-256.pdf` | AES-256 (V5, R6) con contraseña de usuario vacía y de propietario «propietario» |
| `encrypted-aes-256-password.pdf` | AES-256 (R6) con contraseña de usuario «contraseña» (no ASCII) y de propietario «propietario» |
| `encrypted-attachment.pdf` | AES-256 (R6) solo para adjuntos (`/StmF` y `/StrF` identidad, `/EFF`, `/AuthEvent /EFOpen`): el documento se lee sin contraseña y el adjunto (7) necesita «adjunto» |
| `encrypted-unsupported.pdf` | Manejador de seguridad `/Adobe.PubSec` (certificados), no soportado |
| `metadata.pdf` | Diccionario de información con las tres codificaciones de texto: título UTF-16BE en un objeto indirecto (7), autor en PDFDocEncoding con caracteres de 0x80–0xA0, asunto UTF-8 con BOM; fechas con y sin zona, `/Trapped`, una entrada propia (`/Proyecto`) y una vacía. Su XMP (8) trae otro título, que no debe ganar |
| `xmp-metadata.pdf` | PDF 2.0 con XMP comprimido (título, autores, descripción, palabras clave, fechas, `pdf:Producer` como atributo y PDF/A-2b) y un diccionario de información con solo una fecha ilegible |
| `broken-xmp.pdf` | XMP que no es XML válido (prefijo `dc` sin declarar) y diccionario de información con título |
| `outline.pdf` | Cuatro páginas con marcadores de dos niveles: destinos explícitos (`/Fit`, `/XYZ`, `/FitH`, `/FitR`), con nombre en string (árbol de nombres con `/Kids` y `/Limits`, valor `<< /D … >>`) y en nombre PDF (diccionario `/Dests` de PDF 1.1, con un nombre repetido en el árbol), acciones `URI`, `GoToR` y `Named`, un destino roto, color, estilo y un nivel plegado (`/Count` negativo) |
| `broken-outline.pdf` | Marcadores con un `/Next` que vuelve al principio, un `/First` que apunta a un antecesor, un `/Next` a un objeto inexistente y 70 niveles de anidamiento |
| `page-labels.pdf` | 36 páginas con etiquetas en un árbol de números de dos hojas, desordenado: romanos, decimales con prefijo y `/St`, letras que se repiten (`aa`, `bb`) con prefijo UTF-16, solo prefijo, `/St 0` y `/S` desconocido; 5 entradas inválidas (clave repetida, fuera de rango, negativa, de texto y valor que no es un diccionario) |
| `render.pdf` | Cinco páginas para las pruebas visuales del renderizador: formas, curva, transparencia, texto Helvetica e imagen en línea; `/Rotate 90`; `CropBox` desplazado dentro del `MediaBox`; `/UserUnit 2`; `MediaBox` sin área (hayro no puede dibujarla) |
| `lzw-libtiff.bin` | Datos LZW producidos por libtiff (no es un PDF). Lo genera [`lzw_libtiff.py`](lzw_libtiff.py), que necesita Pillow |

Los cifrados los produce un cifrador independiente del descifrador de pdfu,
dentro de `generate.py`: RC4 en Python, MD5 y SHA-2 de `hashlib` y AES del
ejecutable `openssl` (que debe estar en el `PATH`). Todos menos
`encrypted-attachment.pdf` se contrastaron con poppler (`pdfinfo` y
`pdftotext` con `-upw`/`-opw`); poppler no aplica `/EFF`, así que ese se
valida solo contra el cifrador.

Los valores del diccionario de información de `metadata.pdf` coinciden con
los de `pdfinfo -isodates -enc UTF-8 -custom`, salvo la fecha sin zona, que
poppler supone en UTC y pdfu deja sin zona.

Las páginas de `outline.pdf` coinciden con `pdftohtml -xml` y
`pdfinfo -dests`, salvo «Sección 1.1»: pdftohtml no resuelve los `/Dest`
con nombre en string, aunque `pdfinfo -dests` confirma su página.

Para añadir un caso: amplía `generate.py`, regenera, documéntalo aquí y
úsalo en una prueba. Para colecciones grandes de PDFs reales (pdf.js,
GovDocs, PDFs rotos) se usará un corpus externo no versionado (hito M1).
