# Changelog

Formato basado en [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/);
el proyecto sigue [SemVer](https://semver.org/lang/es/).

## [Sin publicar]

### Añadido
- M0: workspace en capas (`pdfu-syntax`, `pdfu-document`, `pdfu-render`, `pdfu-app`, `pdfu-cli`, `pdfu-gui`).
- Lectura de la cabecera `%PDF-x.y`, tolerante a basura en el primer KiB.
- `pdfu info <archivo>`.
- GUI (iced): abrir un PDF y ver su versión y tamaño.
- CI en Linux: rustfmt, clippy pedantic, pruebas, docs, cargo-deny y fuzzing.
- M1 (entrega 1): lexer, modelo de objetos y parser propios; escritura de objetos en sintaxis PDF.
- `pdfu_syntax::File`: apertura perezosa con xref clásica, actualizaciones incrementales (`/Prev`), caché de objetos segura entre hilos y detección de ciclos.
- Tolerancia a `/Length` incorrecto, `endobj` ausente y basura antes de la cabecera.
- `pdfu objects <archivo> [-n N]`.
- Fixtures generados por `tests/fixtures/generate.py`; fuzz targets `parse_object` y `parse_file`.
- M1 (entrega 2): filtros de streams. `FlateDecode` (con `miniz_oxide`, ver ADR 0006), `LZWDecode`, `ASCIIHexDecode`, `ASCII85Decode` y `RunLengthDecode`, con predictores PNG y TIFF. Los códecs de imagen se entregan sin decodificar.
- `File::decode_stream`, con límite de salida contra bombas de descompresión (512 MiB por defecto) y tolerancia a streams truncados.
- `pdfu stream <archivo> <n> [--raw]`.
- Fixture `filters.pdf`, vector LZW de libtiff y fuzz target `decode_filters`.
- M1 (entrega 3): xref streams (PDF 1.5), cadenas `/Prev` mixtas y archivos híbridos (`/XRefStm`). Nueva entrada `XrefEntry::Compressed` para objetos en object streams.
- `pdfu objects` lista también los objetos comprimidos.
- Fixtures `xref-stream.pdf` e `hybrid.pdf`.
- M1 (entrega 4): object streams. `File::get` lee los objetos comprimidos; los object streams decodificados se cachean.
- Fixture `object-streams.pdf`.
- M1 (entrega 5): recuperación de xref rotas. `File::parse` reconstruye la xref y el trailer escaneando el archivo; los objetos con offset incorrecto se buscan en el escaneo. `File::is_recovered`.
- La CLI avisa cuando la xref se reconstruyó.
- Fixtures `no-xref.pdf`, `broken-incremental.pdf`, `shifted-offsets.pdf` y `broken-objstm.pdf`.
- M1 (entrega 6): benchmarks con `criterion` (`cargo bench -p pdfu-syntax`) y job informativo en la CI fuera de los pull requests.
- Corpus externo de regresión: `scripts/corpus.sh fetch|run` descarga PDFs de pdf.js y py-pdf fijados a un commit y los recorre con el ejemplo `corpus` de `pdfu-syntax`. Ver `docs/rendimiento.md`.
- Tolerancias nuevas, halladas con el corpus: archivos sin cabecera `%PDF-` válida (se asume 1.7), `/Root` escrito directo en el trailer, números pegados a palabras clave (`58endobj`) y objetos comprimidos cuyo object stream no existe pero que están escritos sueltos.
- Fixture `missing-objstm.pdf`.
- M2 (entrega 1): catálogo y árbol de páginas en `pdfu-document`. `Document` se apoya en `pdfu_syntax::File` y expone `page_count`, `page(i)` y `pages`; cada `Page` trae `MediaBox`, `CropBox`, `Rotate` y `Resources` heredados (§7.7.3.4), `/UserUnit` y su tamaño visible. Tipos `Rect` y `Rotation`.
- Árboles de páginas rotos: ciclos, hijos repetidos, nodos ilegibles o sin `/Type`, páginas directas en `/Kids`, valores inválidos y `/Count` incorrecto. Si el árbol no da ninguna página, se buscan los objetos `/Type /Page` (`Document::pages_recovered`).
- `Document::from_file`, `Document::catalog` y `Document::is_encrypted`; error `DocumentError::InvalidCatalog`.
- `pdfu pages <archivo>`; `pdfu info` muestra páginas, tamaño de la primera y si está cifrado. La GUI muestra el número de páginas.
- Benchmark `open-document` (1000 y 10 000 páginas) y fuzz target `open_document`. El recorrido del corpus pasa a `pdfu-document` y cuenta también catálogos y páginas.
- Fixtures `page-tree.pdf`, `broken-page-tree.pdf`, `no-page-tree.pdf` y `bad-root-entry.pdf`.
- M2 (entrega 2): descifrado de solo lectura (Standard Security Handler, R2 a R6): RC4, AES-128 y AES-256, filtros de cifrado con nombre, `/EncryptMetadata` y adjuntos cifrados aparte (`/EFF`). Ver ADR 0007.
- `File::parse_with_password`, `File::encryption` (estado, algoritmo, revisión y permisos) y `Stream::object_id`; error `SyntaxErrorKind::EncryptedData` para los streams que no se pueden descifrar.
- `Document::open_with_password`, `Document::from_bytes_with_password` y `Document::encryption`; errores `DocumentError::PasswordRequired` y `DocumentError::UnsupportedEncryption`.
- `pdfu --password` (también `PDFU_PASSWORD`); `pdfu info` muestra el algoritmo, la contraseña usada y los permisos. La GUI pide la contraseña de los documentos cifrados.
- El recorrido del corpus usa las contraseñas publicadas por pdf.js (`--passwords`, `--password`) y cuenta los cifrados por estado.
- Fixtures `encrypted-rc4-40.pdf`, `encrypted-rc4-128.pdf`, `encrypted-aes-128.pdf`, `encrypted-aes-256.pdf`, `encrypted-aes-256-password.pdf`, `encrypted-attachment.pdf` y `encrypted-unsupported.pdf`.
- M2 (entrega 3): metadatos. `Document::metadata` devuelve `Metadata`: el diccionario de información (`DocumentInfo`, con entradas propias y fechas ilegibles aparte), el XMP (`Xmp`, leído con `roxmltree`; ver ADR 0008) y una vista combinada que da prioridad al diccionario. Se leen una vez y se comparten entre clones.
- `decode_text_string` (PDFDocEncoding, UTF-16BE/LE y UTF-8 con BOM) y `PdfDate` (fechas PDF tolerantes e ISO 8601 de XMP).
- `pdfu info` muestra título, autor, asunto, palabras clave, creador, productor, fechas y conformidad PDF/A; `pdfu info --json` da páginas, metadatos y cifrado en JSON. Los caracteres de control de los metadatos se muestran escapados.
- La GUI muestra el título del documento en la línea de estado.
- El recorrido del corpus cuenta diccionarios de información, XMP legibles e ilegibles, títulos y fechas ilegibles; el fuzz target `open_document` lee los metadatos.
- Fixtures `metadata.pdf`, `xmp-metadata.pdf` y `broken-xmp.pdf`.
- M2 (entrega 4): marcadores y destinos. `Document::outline` devuelve los `OutlineItem` (título, `Target`, plegado, color, negrita y cursiva, hijos), tolerando ciclos, enlaces rotos y más de `MAX_OUTLINE_DEPTH` niveles.
- Destinos: `Destination` (página y `View`, los 8 encuadres de la norma) y `Target` para las acciones `GoTo`, `GoToR`, `URI`, `Launch`, `Named` y `JavaScript`. `Document::named_destinations` lee el árbol de nombres `/Names /Dests` y el diccionario `/Dests` de PDF 1.1; `Document::page_index` da el índice de la página de un objeto.
- `pdfu outline` y `pdfu dests` (texto y `--json`); `pdfu info` cuenta marcadores y destinos con nombre, y `pdfu info --json` incluye el árbol de marcadores.
- El recorrido del corpus cuenta marcadores, destinos con nombre y destinos rotos; el fuzz target `open_document` comprueba que todo destino lleva a una página existente.
- Fixtures `outline.pdf` y `broken-outline.pdf`.
- M2 (entrega 5): parser de objetos tolerante, como pdf.js y poppler. Dentro de diccionarios y arrays se saltan los bytes y tokens que no forman un valor (`)` o `>` sueltos, palabras sueltas como la de `/Arial,Unicode MS`, la `R` de `26  R` sin generación, números mal formados); se descartan las claves que no son nombres y las claves sin un valor válido; un `>>` dentro de un array o una palabra clave estructural (`endobj`, `stream`, `xref`…) cierra lo que quede abierto. Un fin de archivo dentro de un objeto sigue siendo un error.
- Comparación del número de páginas de todo el corpus con `pdfinfo` (criterio de salida de M2; ver `docs/rendimiento.md`).
- Fixtures `missing-pages-entry.pdf` y `single-kid-page-tree.pdf`.
- M2 (entrega 6): etiquetas de página. `Document::page_labels` devuelve `PageLabels` (rangos `LabelRange` con `NumberingStyle`, prefijo y primer número) y `Document::page_label` la etiqueta de cada página. Los números que un estilo no puede escribir (más de `MAX_ROMAN` en romanos, más de `MAX_LETTERS` en letras) salen en decimal.
- `pdfu pages` muestra la etiqueta de cada página y admite `--json`; `pdfu info` resume los rangos de etiquetas y `pdfu info --json` los incluye.
- El recorrido del corpus cuenta documentos y rangos con etiquetas y las entradas inválidas; el fuzz target `open_document` comprueba que las etiquetas tienen longitud acotada.
- Fixture `page-labels.pdf`.
- M3 (entrega 1): renderizado con `HayroRenderer`, adaptador de `hayro` 0.10 (Rust puro) detrás del puerto `PageRenderer` (ADR 0010). El tamaño del pixmap lo decide el modelo de `pdfu-document` (también `/UserUnit`); los pánicos del motor se convierten en `RenderError::Engine`.
- `pdfu render <archivo> [--page N] [--dpi D] -o salida.png`.
- `File::shared_bytes`, `File::password` (la contraseña aceptada, normalizada con SASLprep en R5/R6), `Document::shared_bytes` y `Document::password`, para que otros lectores (como hayro) usen los mismos bytes y la misma contraseña.
- Pruebas de regresión visual de `pdfu-render` con imágenes de referencia y tolerancia (`PDFU_UPDATE_REFERENCES=1` para regenerarlas); fixture `render.pdf`.
- `scripts/corpus.sh render` y ejemplo `render_corpus` de `pdfu-render`: dibuja todas las páginas del corpus y exige ≥99,5 % y ningún tamaño distinto del modelo; paso nuevo en el job `corpus` de la CI.
- M3 (entrega 2): render por regiones (tiles). `RenderRequest` lleva una `region: Option<PixelRect>` en píxeles de la página completa; con región, la página puede medir hasta `MAX_PAGE_SIDE` (2^20 px por lado) y solo la región debe caber en `MAX_DIMENSION`. `page_pixel_size` da el tamaño de la página a una escala (el mismo redondeo para la vista y el motor), `PixelRect::tiles` la divide en tiles y `RenderRequest::new`/`with_region` construyen las peticiones.
- Benchmarks de render (`cargo bench -p pdfu-render`): página sencilla y pesada a 72 y 150 ppp, primer render de un documento y un tile a 400 %; en el job de benchmarks de la CI.
- Fuzz target `render_page`: las 3 primeras páginas a 64 px y una región de cada una.
- Regresión visual del corpus: `scripts/corpus.sh render` compara una huella de cada página (luminancia 8 × 8 y color 2 × 2) con `tests/render-fingerprints.tsv`; `UPDATE_FINGERPRINTS=1` la regenera.
- M4 (entrega 1): visor de páginas en la GUI ([ADR 0011](docs/adr/0011-arquitectura-del-visor.md)).
  - Scroll continuo por tiles de 512 px, con zoom (ajustar al ancho o a la página, del 10 % al 3200 %) y HiDPI.
  - Indicador de página con su etiqueta; ir a una página por etiqueta o por número.
  - Atajos de teclado.
  - Abrir arrastrando el archivo o con `pdfu-gui archivo.pdf`.
- `pdfu_render::pool::RenderPool`: hilos de render con una cola que `submit` sustituye entera. Lo que está en marcha termina y no se repite. Los pánicos del motor se entregan como `RenderError::Engine`.
- `pdfu_app::viewer`:
  - maquetación continua (`Layout`, `PageSizes`, `Zoom`);
  - planificación de tiles por prioridad (`TileKey`);
  - caché LRU con presupuesto de memoria (`TileCache`);
  - navegación (`Navigation`, ir a una página por texto);
  - `Viewer::placed_tiles` para dibujarlos.
- Acciones nuevas en `pdfu-app`: `Scrolled`, `Resized`, `ScaleFactorChanged`, `ZoomIn`, `ZoomOut`, `SetZoom`, `Navigate`, `GoToPage` y `TileRendered`.
- Efectos nuevos en `pdfu-app`: `Render(RenderTiles)`, `CancelRendering`, `ScrollTo` y `Batch`, con `Effect::batch` y `Effect::into_vec`.

### Cambiado
- `Effect::LoadDocument` de `pdfu-app` lleva la contraseña: `{ path, password }`; `load_document` la recibe.
- `Document::is_encrypted` usa el estado de cifrado de `File`.
- `load_document` lee los metadatos fuera del hilo de la interfaz.
- `Document::from_bytes` analiza el archivo completo (xref, catálogo y páginas), no solo la cabecera.
- `File::parse` reconstruye la xref también cuando se lee pero `/Root` no lleva a un catálogo (entradas corruptas, p. ej. tras convertir el archivo como texto).
- Un objeto que la xref da por usado pero que no está definido en ninguna parte del archivo (su offset apunta a otro objeto o fuera del archivo) se lee como `null` (§7.3.10), como en los lectores habituales, en vez de dar `ObjectMismatch`.
- Los números pegados a letras ya no son `InvalidNumber`: el número termina donde empiezan las letras.
- `SyntaxErrorKind::UnsupportedXrefStream` desaparece; nuevo `InvalidObjectStream`.
- Los números terminan donde acaban sus cifras aunque los siga cualquier otro carácter (`297.6;`), no solo una letra.
- Los dígitos hexadecimales inválidos de un string `<…>` se ignoran, como en pdf.js; `SyntaxErrorKind::InvalidHexString` desaparece.
- Un objeto indirecto vacío (`1 0 obj endobj`) se lee como `null`, no como un error.
- Los diccionarios y arrays con tokens inválidos se leen sin ellos en vez de dar `UnexpectedToken`.
- `File::parse` reconstruye la xref también cuando el `/Pages` del catálogo no lleva a un diccionario (objeto ausente de la xref), y se queda con la reconstrucción si encuentra un catálogo.
- Un `/Kids` que apunta a un solo nodo del árbol de páginas, en lugar de a un array, se lee como un array de un elemento, como en poppler.

- Nueva variante `RenderError::Engine` para los fallos del motor de renderizado.
- `RenderRequest` tiene un campo nuevo, `region`: se construye con `RenderRequest::new`. Nueva variante `RenderError::InvalidRegion`.
- El ejemplo `render_corpus` exige que cada pixmap mida exactamente lo que da `page_pixel_size` (antes admitía 1 px de diferencia).
- `Effect` ya no implementa `Eq` (los desplazamientos son `f32`). Abrir otro documento cancela los tiles pendientes del anterior, y uno recién abierto devuelve la vista al principio (`Effect::ScrollTo`).
- La GUI lee el documento en un hilo propio, no en el ejecutor de iced.
- iced con la característica `image-without-codecs` (widget de imagen para píxeles ya decodificados, sin decodificadores de PNG ni JPEG).

### Corregido
- Coste cuadrático en object streams con objetos sin cerrar (lo encontró el fuzzing tras el parser tolerante): cada objeto se lee ahora solo hasta el offset del siguiente, como en poppler. Un archivo de 26 KiB pasaba de 140 ms a 3 ms.
- `scripts/corpus.sh fetch` en Git Bash (Windows): desactiva `core.autocrlf` en las copias del corpus (la conversión de finales de línea alteraba algún PDF y cambiaba los resultados frente a Linux) y evita que MSYS convierta el patrón `/test/test_manifest.json` en una ruta de Windows (no se descargaban las contraseñas de pdf.js).
- La búsqueda de `endstream` en streams con `/Length` incorrecto era cuadrática con muchos streams sin `endstream`; ahora usa un índice de posiciones calculado una vez (lineal).
- CI: el job de fuzzing compilaba para `x86_64-unknown-linux-musl` (target por defecto del `cargo-fuzz` precompilado), incompatible con AddressSanitizer. Ahora usa el target del host y guarda como artefacto las entradas que provoquen fallos.
