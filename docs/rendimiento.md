# Rendimiento y robustez: benchmarks, corpus y fuzzing

Tres herramientas vigilan que pdfu (lectura y renderizado) sea rápido y no
se rompa con PDFs reales. Ninguna versiona archivos grandes en el repositorio.

## Benchmarks (`criterion`)

```sh
cargo bench -p pdfu-syntax                      # capa sintáctica (~2 min)
cargo bench -p pdfu-document                    # modelo de documento
cargo bench -p pdfu-render                      # renderizado (hayro)
cargo bench -p pdfu-syntax -- --quick           # rápido, menos preciso
cargo bench -p pdfu-syntax -- open/             # solo un grupo
```

Los PDFs se generan en memoria al empezar, de forma determinista. En
[pdfu-syntax](../crates/pdfu-syntax/benches/syntax.rs):

| PDF | Contenido |
|---|---|
| `classic-1000` | 1000 páginas, xref clásica, un stream de contenido por página |
| `modern-1000` | Las mismas páginas en object streams (100 objetos por stream) con xref stream Flate + PNG Up |
| `xref-100k` | Xref clásica de 100 000 entradas |

| Grupo | Qué mide |
|---|---|
| `open/*` | `File::parse`: cabecera, `startxref`, xref y trailer (sin cargar objetos) |
| `load-all-objects/*` | `File::parse` y después todos los objetos de la xref |
| `recover/*` | Apertura sin `startxref`: escaneo y reconstrucción de la xref |
| `decode/flate` | `FlateDecode` de 1 MiB de contenido típico |

En [pdfu-document](../crates/pdfu-document/benches/document.rs),
`open-document/1000` y `open-document/10000`: `Document::from_bytes` (xref,
catálogo y árbol de páginas completo) con árboles equilibrados de nodos de 10
hijos, cuyas páginas heredan `MediaBox` y `Resources` de la raíz.

En [pdfu-render](../crates/pdfu-render/benches/render.rs), con la primera
página de `tests/fixtures/render.pdf` (`simple`: formas, texto, una imagen en
línea) y una página generada (`heavy`: 2000 curvas, 200 rectángulos
semitransparentes, 60 líneas de texto y una imagen de 256 × 256):

| Grupo | Qué mide |
|---|---|
| `render-page/*` | Dibujar la página ya leída a 72 y 150 ppp |
| `first-render/*` | Abrir el documento (pdfu y hayro) y dibujar la primera página a 150 ppp: lo que tarda el visor en enseñar algo |
| `render-tile/heavy-400%` | Un tile de 256 × 256 del centro de la página pesada a 400 % |

Para comparar un cambio, `criterion` guarda una línea base con nombre:

```sh
git switch main && cargo bench -p pdfu-syntax -- --save-baseline main
git switch mi-rama && cargo bench -p pdfu-syntax -- --baseline main
```

La CI ejecuta los benchmarks en modo rápido en cada push a `main` y deja los
tiempos en el resumen del job. Los runners compartidos tienen mucho ruido: son
una referencia, no una compuerta.

### Referencia (diciembre de 2026)

`--quick`, máquina de desarrollo en reposo (Windows, `x86_64-pc-windows-gnu`).
Con otros programas consumiendo CPU, los mismos benchmarks salen hasta el
doble de lentos: compara siempre dos ejecuciones en las mismas condiciones, y
usa `decode/flate` (que casi nunca cambia) como control del ruido.

| Benchmark | Tiempo |
|---|---|
| `open/classic-1000` | 386 µs |
| `open/modern-1000` | 323 µs |
| `open/xref-100k` | 19.8 ms |
| `load-all-objects/classic-1000` | 10.5 ms |
| `load-all-objects/modern-1000` | 9.25 ms |
| `recover/classic-1000` | 4.75 ms |
| `recover/modern-1000` | 2.55 ms |
| `decode/flate` | 839 µs (1.2 GiB/s) |
| `open-document/1000` | 2.8 ms |
| `open-document/10000` | 26.4 ms |

Renderizado (M3, entrega 2), sin `--quick`, en la misma máquina con
Windows y con Linux (WSL 2):

| Benchmark | Windows | Linux |
|---|---|---|
| `render-page/simple/72dpi` | 178 µs | 97 µs |
| `render-page/simple/150dpi` | 378 µs | 195 µs |
| `render-page/heavy/72dpi` | 63.4 ms | 43.8 ms |
| `render-page/heavy/150dpi` | 110 ms | 99.7 ms |
| `first-render/simple` | 406 µs | 238 µs |
| `first-render/heavy` | 110 ms | 100 ms |
| `render-tile/heavy-400%` | 13.9 ms | 11.0 ms |

El primer render de la página pesada queda por debajo del objetivo de M4
(primera página en menos de 200 ms), y un tile a 400 % cuesta unas 8 veces
menos que la página entera a 150 ppp: con zoom alto, el visor puede dibujar
solo los tiles visibles.

## Corpus externo de regresión

```sh
scripts/corpus.sh fetch    # descarga en corpus/ (unos 160 MB, ignorado por git)
scripts/corpus.sh run      # lo recorre; falla si se abre menos del 99 %
```

`fetch` hace un checkout parcial (`sparse-checkout`, sin historia) de dos
repositorios fijados a un commit, para que los resultados sean reproducibles:

| Fuente | Contenido |
|---|---|
| [pdf.js](https://github.com/mozilla/pdf.js) `test/pdfs` | ~1100 PDFs de regresión de Firefox: muchos rotos a propósito, fuzzeados o con productores raros |
| [py-pdf/sample-files](https://github.com/py-pdf/sample-files) | PDFs variados de productores conocidos |

Los archivos no se redistribuyen: cada uno conserva la licencia de su proyecto.
Para cambiar de versión, se actualiza el commit en el script (la caché de la CI
depende del contenido del script, así que se renueva sola).

`run` ejecuta el ejemplo [`corpus`](../crates/pdfu-document/examples/corpus.rs)
en modo release. Por cada archivo, en paralelo: `File::parse`, todos los
objetos de la xref (también los comprimidos), todos los streams decodificados
y, por último, el documento (catálogo y árbol de páginas). Todo va dentro de
`catch_unwind` para que un pánico se informe como bug en vez de abortar.
Clasifica cada archivo:

- **Fatal:** `File::parse` falla. Es lo que mide el criterio de salida de M1.
- **Abierto**, con o sin objetos ilegibles; los errores se agrupan por clase,
  con un archivo de ejemplo por clase para depurar con `pdfu objects`.
- **Cifrado:** se abre con la contraseña vacía o con la publicada en las
  pruebas de pdf.js (su `test_manifest.json`, que `fetch` también descarga, y
  unas pocas de `api_spec.js` y de py-pdf, en el script). Si aun así no se
  puede descifrar, sus errores no se cuentan.
- **Pánico:** siempre es un bug, y hace fallar la ejecución.

Y cada documento abierto: con páginas (indicando si el árbol se recuperó
buscando `/Type /Page`), sin páginas o sin catálogo válido, con la lista de
los dudosos.

La CI lo ejecuta en cada push y pull request (job `corpus`).

También se puede usar con cualquier carpeta: `cargo run --release -p
pdfu-document --example corpus -- ~/Documentos`.

### Resultados al cerrar M1

1173 PDFs (pdf.js `79cabe36`, py-pdf `ef81aaf7`), mismos resultados en Linux
y Windows:

| Resultado | Archivos |
|---|---|
| **Abiertos** | **1170 (99,74 %)** |
| · sin ningún error en objetos ni streams | 1137 (96,93 %) |
| · con la xref reconstruida | 29 |
| · cifrados (se decodificarán en M2) | 27 |
| · con algún objeto o stream ilegible | 12 |
| Fatales | 3 |
| Pánicos | 0 |

Los 3 fatales son archivos destruidos a propósito: un linealizado truncado sin
catálogo (`REDHAT-1531897-0`), un catálogo cuyo diccionario no se cierra
(`bug1020226`) y un catálogo mutilado por un fuzzer (`poppler-742-0-fuzzed`).
El último se abriría con un parser de objetos más tolerante (pendiente en M2).

Los objetos ilegibles de archivos abiertos se reparten entre streams corruptos
de archivos fuzzeados, el filtro `/BrotliDecode` (aún no estándar; 4 archivos)
y diccionarios con sintaxis rota (nombres con espacios, `)` sueltos).

Recorrer el corpus completo (125 000 objetos, todos los streams decodificados)
lleva unos 5 s en release con 16 hilos; el archivo más lento, menos de 0,7 s.

### Resultados de M2, entrega 1

La reconstrucción de la xref cuando `/Root` no lleva a un catálogo abrió del
todo 2 archivos más: 31 con la xref reconstruida y 1139 sin ningún error. A
nivel de documento:

| Resultado | Documentos |
|---|---|
| Con páginas | 1165 (2309 páginas) |
| · árbol recuperado buscando `/Type /Page` | 10 (7 cifrados, cuya raíz está en un object stream cifrado) |
| Sin páginas | 5: 4 rotos o con todo en object streams Brotli, 1 cifrado |
| Sin catálogo válido | 0 |

### Resultados de M2, entrega 2

Con el descifrado, los 27 cifrados del corpus (R2 ×1, R3 ×3, R4 ×10, R5 ×1 y
R6 ×12) se leen salvo uno:

| Cifrados | Archivos |
|---|---|
| Con contraseña de usuario vacía | 16 (2 solo cifran los adjuntos) |
| Con la contraseña conocida | 10 (de usuario o de propietario; también SASLprep) |
| Sin descifrar | 1: `PDFBOX-4352-0`, con el diccionario `/Encrypt` destruido por un fuzzer |

Ahora sus errores cuentan como los de cualquier archivo: los únicos son los
2 adjuntos cifrados con contraseña propia y 10 objetos vacíos
(`1 0 obj endobj`) de `bug1782186`. A nivel de documento, 1165 con páginas
(2309), 4 con el árbol recuperado (antes 10) y 4 sin páginas (antes 5).

### Resultados de M2, entrega 3

Metadatos de los 1169 documentos con catálogo válido (con o sin páginas):

| Metadatos | Documentos |
|---|---|
| Con diccionario de información | 556 |
| Con XMP legible | 330 |
| Con XMP ilegible | 2 (`bug854315`, `issue20453`: prefijos de espacio de nombres sin declarar) |
| Con título (del diccionario o del XMP) | 153 |
| Con fechas ilegibles | 0 |

Contraste con `pdfinfo -isodates -enc UTF-8` (poppler) en los 1146 archivos
que abren los dos: de 2195 campos del diccionario de información (título,
autor, asunto, palabras clave, creador, productor y fechas, comparando las
fechas hasta los segundos), 2185 coinciden. Las 10 diferencias:

| Archivo | Campos | Motivo |
|---|---|---|
| `PDFBOX-3148-2-fuzzed` | 4 | Fuzzeado: la xref stream no incluye el objeto `/Info`; poppler la reconstruye y pdfu no (tampoco encuentra las páginas) |
| `imagemagick-*` | 4 | Títulos con un `NUL` final: pdfu lo quita |
| `crypt_filters` | 1 | Título cifrado con un filtro de cifrado con nombre: pdfu lo descifra y poppler muestra bytes cifrados |
| `issue9252` | 1 | Fecha `2017124`: poppler lee el día como 4; pdfu, como pdf.js, ignora la cifra suelta y deja el día 1 |

### Resultados de M2, entrega 4

| Navegación | Documentos |
|---|---|
| Con marcadores | 157 (453 marcadores) |
| Con destinos con nombre | 22 (2763 destinos) |
| Marcadores o destinos con nombre rotos | 0 |

Contraste con poppler:

- **Marcadores** (`pdftohtml -xml`, que da el árbol con la página de cada
  destino): en los 154 archivos que tienen marcadores para alguno de los
  dos, 402 de 404 coinciden en nivel, título y página. Diferencias:
  `issue14267` tiene un carácter de control en un título, que poppler quita
  y pdfu conserva (la CLI lo muestra escapado), y en `issue19474` pdfu da la
  página de un `/Dest` con nombre en string, que pdftohtml no resuelve. Además, en 4
  archivos solo pdfu da marcadores: 3 cifrados que prohíben copiar, con los
  que pdftohtml se niega a trabajar, y `issue22370`, que poppler no abre.
- **Destinos con nombre** (`pdfinfo -dests`): 2763 de 2763 iguales en
  nombre y página.

### Resultados de M2, entrega 5

Con el parser tolerante y la reconstrucción de la xref cuando el catálogo no
lleva a su árbol de páginas (mismos resultados en Linux y Windows):

| Resultado | Archivos |
|---|---|
| **Abiertos** | **1172 (99,91 %)** |
| · sin ningún error en objetos ni streams | 1157 (98,64 %) |
| · con la xref reconstruida | 37 |
| · con algún objeto o stream ilegible | 14 |
| Fatales | 1 (`REDHAT-1531897-0`: xref stream con `/W` absurdo y sin catálogo; irrecuperable) |
| Pánicos | 0 |

| Resultado | Documentos |
|---|---|
| Con páginas | 1169 (2316 páginas) |
| · árbol recuperado buscando `/Type /Page` | 4 |
| Sin páginas | 2 (`Brotli-Prototype-FileA`: todo en object streams Brotli; `poppler-85140-0`: árbol destruido) |

Se abren 2 de los 3 fatales de M1: `bug1020226` (catálogo sin `>>`) y
`poppler-742-0-fuzzed` (diccionarios mutilados). Además, `issue22011` da 57
páginas en vez de 56 (una tenía un `)` suelto) y `issue19484_1` e
`issue19484_2` pasan de 27 y 26 objetos ilegibles a 9 y 8, porque su xref no
llevaba al árbol de páginas y ahora se reconstruye. El objeto ilegible nuevo
es de `unreadablemetadata`, que ahora se lee entero: un stream sin
`endstream`, que poppler también señala. Los metadatos, que antes se
contrastaron en 1146 archivos, ahora coinciden en 2196 de 2203 campos de 1147.
La única diferencia nueva es el título UTF-16 de `poppler-742-0-fuzzed`, que
acaba en un byte suelto: pdfu pone `�` y poppler lo descarta.

**Número de páginas frente a `pdfinfo`** (criterio de salida de M2): de los
1148 archivos que abren los dos (con las contraseñas de pdf.js), 1146 dan el
mismo número de páginas. Las 2 diferencias son a favor de pdfu:

| Archivo | pdfu | poppler | Motivo |
|---|---|---|---|
| `Pages-tree-refs` | 1 | 2 | Una sola página real y un ciclo de nodos vacíos (3 → 4 → 5 → 3): poppler da el `/Count 2` de la raíz, pero no puede cargar la segunda («Loop in Pages tree») |
| `unreadablemetadata` (py-pdf) | 3 | 4 | Falta el objeto `/Pages`: pdfu encuentra las 3 páginas del archivo; poppler da 4 pero no puede cargar ninguna («Top-level pages object is wrong type») |

Además, 14 archivos solo los abre pdfu (12 con páginas). Solo
`PDFBOX-4352-0` lo abre solo poppler: su `/Encrypt` está destruido por un
fuzzer y poppler lo ignora. En `bug1782186`, poppler tampoco descifra
(revisión 4 sin `/V`) pero da la misma página que pdfu con la contraseña.
Antes de esta entrega diferían también `PDFBOX-3148-2-fuzzed` (el `/Pages`
no está en la xref) y `poppler-937-0-fuzzed` (`/Kids` apunta a una sola
página en lugar de a un array); ahora coinciden.

### Resultados de M2, entrega 6

| Etiquetas de página | Documentos |
|---|---|
| Con etiquetas | 24 (34 rangos) |
| Con entradas inválidas | 2: `issue14847` (2 rangos que empiezan después de la última página) y `TAMReview` (la clave 0 repetida, con el mismo valor) |

Contraste con pypdf 6.1 (`PdfReader.page_labels`, que da el número de
página a las páginas sin rango): los 24 documentos con etiquetas son los
mismos para los dos, y las 304 páginas de esos documentos tienen la misma
etiqueta. Entre ellos está `bad-PageLabels`, con un prefijo UTF-16 y
`/St 3` («X3», como espera pdf.js). poppler no tiene una herramienta que
muestre las etiquetas.

pypdf no sirve para el fixture `page-labels.pdf`: exige `/Limits` en los
nodos intermedios del árbol, que pdfu no necesita porque recorre el árbol
entero.

### Resultados de M3, entrega 1 (renderizado con hayro)

`scripts/corpus.sh render` dibuja todas las páginas de los archivos que pdfu
abre, a 36 ppp (escala 0,5), con `HayroRenderer` (ver
[ADR 0010](adr/0010-renderizado-con-hayro.md)):

| Renderizado del corpus | Resultado |
|---|---|
| Páginas pedidas | 2316 (de 1171 archivos abiertos) |
| Páginas dibujadas | 2306 (99,57 %) |
| Pánicos | 0 |
| Pixmaps con un tamaño distinto del modelo | 0 |
| Tiempo total (release, 16 hilos, Windows) | 5,5 s |

Las 10 páginas que fallan:

| Causa | Archivos (páginas) |
|---|---|
| hayro no lee archivos rotos que pdfu sí abre (`invalid PDF`) | 5 (5): `bug1020226`, `issue15590`, `issue9105_other`, `poppler-742-0-fuzzed`, `poppler-937-0-fuzzed` |
| Cifrado solo de adjuntos: hayro exige la contraseña igualmente | 2 (2): `auth-event-ef-open`, `encrypted-attachment` (este, como `invalid PDF`) |
| CropBox ∩ MediaBox vacío: hayro recortaría todo (error explícito) | 1 (3): `boundingBox_invalid` |

Antes de que el tamaño lo decidiera el modelo, 7 páginas de 5 archivos
medían distinto en hayro: las de `/UserUnit` (`bug1947248_forms`,
`bug1947248_text`, `issue19176`), que hayro ignora, y las de cajas inválidas.

Las páginas más lentas (con las páginas de cada archivo en paralelo):
`issue16263` (1 página, 5,1 s), `issue19517` (1 página de 8403 × 6304 px a
36 ppp, 3,3 s) y `freeculture` (352 páginas, 2,3 s). Medir y acotar estos
casos es parte de la entrega 2 (benchmarks del render).

**Contraste con poppler.** La primera página de cada archivo, a 36 ppp, con
`pdftoppm -cropbox` (poppler de MiKTeX, antiguo) y con pdfu. Diferencia
media en niveles de gris (0–255) de 1147 páginas comparadas:

| Diferencia media | Páginas |
|---|---|
| ≤ 1 | 480 (41,8 %) |
| ≤ 2 | 671 (58,5 %) |
| ≤ 5 | 863 (75,2 %) |
| ≤ 10 | 992 (86,5 %) |
| ≤ 20 | 1088 (94,9 %) |

Las diferencias pequeñas son de antialiasing y de fuentes sustitutas (este
poppler no tiene Symbol ni Arial Unicode). Revisadas a ojo las 30 peores,
en casi todas acierta hayro: imágenes JPEG 2000, DCT y XObject que este
poppler no dibuja (`xobject-image`, `issue5481`, `issue5549`, `issue5475`,
`jpx_subsampling`, `issue19326`), máscaras suaves (`smask_alpha_bc`),
patrones de mosaico (`issue15716`, `tiling_shading_ctm`), DeviceN
(`devicen-none-zero-domain`) y `/UserUnit` (`issue19176`, que poppler dibuja
de 6 × 5 px). En `issue16038` poppler dibuja mejor los patrones de líneas
finas a 36 ppp; a 200 ppp los dos coinciden. En `bug1552113` no está claro
cuál acierta. 6 páginas difieren en tamaño en más de 1 px: las 3 con
`/UserUnit` (poppler lo ignora) y 3 con cajas que poppler reduce a 1 × 1 px
(`issue19484_1`, `issue19484_2`, `unreadablemetadata`) y pdfu sustituye
como pdf.js.

### Resultados de M3, entrega 2 (regresión visual del corpus)

`scripts/corpus.sh render` compara ahora la huella de cada página dibujada
(luminancia media de una rejilla de 8 × 8 y color medio de una de 2 × 2, 76
bytes) con [`tests/render-fingerprints.tsv`](../tests/render-fingerprints.tsv).
Falla si una página cambia de tamaño, se aleja más de 8 niveles en algún
byte, deja de dibujarse o aparece sin huella. El archivo ocupa 460 KB (unos
88 KB comprimido en git) y no contiene ninguna imagen de los PDFs.

Las huellas se generaron en Windows y en Linux coinciden exactamente
(distancia máxima 0 en las 2306 páginas): el margen de 8 niveles queda para
diferencias de antialiasing entre CPUs. Las pruebas del módulo comprueban que
un bloque negro de 40 × 40 en una página de 80 × 80 se detecta, que un píxel
suelto no, y que un rojo y un verde de la misma luminancia se distinguen.

## Fuzzing

```sh
cd fuzz
cargo +nightly fuzz run parse_file -- -max_total_time=900
```

Targets: `parse_header`, `parse_object`, `parse_file` (abre, carga todos los
objetos y decodifica los streams con un límite de 16 MiB), `decode_filters` y
`open_document` (catálogo, árbol de páginas, geometría, metadatos y
marcadores: tamaños siempre finitos, fechas que se escriben y releen igual y
destinos que llevan a páginas existentes).
En la CI corren 60 s por target en cada push y 15 minutos los lunes. Como
semilla de `parse_file` y `open_document` se usan los fixtures y los PDFs de
menos de 64 KiB del corpus externo.

### Resultados al cerrar M1

En Linux (WSL, nightly), sin ningún fallo:

| Target | Tiempo | Ejecuciones |
|---|---|---|
| `parse_file` (918 semillas) | 15 min | 181 000 |
| `parse_object` | 5 min | 2,1 M |
| `decode_filters` | 5 min | 3,4 M |
| `parse_header` | 1 min | 1,5 M |

### Resultados de M2, entrega 1

`open_document` 5 min (77 000 ejecuciones, 922 semillas) y `parse_file` 2 min
tras los cambios en `File::parse`, sin ningún fallo.

### Resultados de M2, entrega 4

`open_document` 5 min (48 700 ejecuciones, 304 semillas con marcadores,
destinos o metadatos) y `parse_file` 1 min, sin fallos en pdfu. La primera
pasada encontró un error en el propio fuzz target: comprobaba la profundidad
máxima también en la lista vacía de hijos del último nivel.

### Resultados de M2, entrega 5

Tras el parser tolerante, con 935 semillas (fixtures y PDFs del corpus de
menos de 64 KiB), sin ningún fallo:

| Target | Tiempo | Ejecuciones |
|---|---|---|
| `parse_object` | 5 min | 1,4 M |
| `parse_file` | 5 min | 40 000 |
| `open_document` | 3 min | 32 800 |

libFuzzer marcó algunas entradas como lentas; ejecutadas solas tardan de 1
a 25 ms (con AddressSanitizer). Una de ellas sí escondía un coste
cuadrático, que se encontró en la entrega 6 (ver abajo).

### Cierre de M2 (entrega 6)

Una entrada de `parse_file` tardaba 1,6 s con AddressSanitizer (140 ms en
release, con 26 KiB): un object stream con un array sin cerrar, que el
parser tolerante leía hasta el final de los datos una vez por cada objeto
del stream. Ahora cada objeto acaba donde empieza el siguiente, como en
poppler, y tarda 3 ms. Después, en Linux, con 936 semillas y sin ningún
fallo ni entradas lentas:

| Target | Tiempo | Ejecuciones |
|---|---|---|
| `open_document` (con etiquetas de página) | 15 min | 182 670 |
| `parse_file` | 5 min | 55 600 (antes del arreglo, 30 500 en el mismo tiempo) |

### Resultados de M3, entrega 1

Tras pasar la contraseña aceptada de `pdfu-syntax` a `File::password`, en
Linux con 937 semillas y sin ningún fallo: `parse_file` 2 min (19 970
ejecuciones) y `open_document` 5 min (65 130). El renderizado aún no tiene
fuzz target propio (entrega 2); los pánicos de hayro se capturan y en el
corpus no hay ninguno.

### Cierre de M3 (entrega 2)

Fuzz target nuevo, `render_page`: dibuja las 3 primeras páginas a 64 px y
una región de cada una. En Linux, con 937 semillas, 11 min (7707
ejecuciones) sin ningún fallo de pdfu ni pánicos de hayro. Las entradas más
lentas son de hayro, no bucles: variantes de `issue16263` (la máscara de
34 862 × 4332 px, unos 4 s en release y hasta 54 s con AddressSanitizer) y
una imagen JBIG2 corrupta de 399 × 400 (0,7 s en release). Por eso las
pasadas locales usan `-timeout=120`; en la CI rige el valor por defecto de
libFuzzer (20 min). Una primera pasada se invalidó porque el equipo se
suspendió (libFuzzer midió un «timeout» de 5749 s en una pasada de 10 min).
