# Hoja de ruta

Seguimiento de hitos de **pdfu**. Se abordan en orden; cada uno termina con
algo demostrable (CLI o GUI) y cumpliendo la *Definition of Done* de
[CONTRIBUTING.md](CONTRIBUTING.md#definition-of-done).

**Leyenda:** ✅ hecho · 🚧 en curso · ⏳ pendiente · 🔀 decisión pendiente

## Dónde estamos

> **Hito actual: M4, Visor en la GUI (⏳).** M3 cerrado: pdfu dibuja páginas
> con un adaptador de `hayro` (Rust puro) detrás del puerto `PageRenderer`
> ([ADR 0010](docs/adr/0010-renderizado-con-hayro.md)), enteras o por
> regiones (tiles), y `pdfu render` las guarda en PNG. En el corpus se dibuja
> el 99,57 % de las páginas sin pánicos ni discrepancias de tamaño, y la
> huella de cada una queda versionada como regresión visual (idéntica en
> Windows y Linux). La página pesada de los benchmarks tarda 100–110 ms en
> el primer render, por debajo del objetivo de M4. Ver
> [docs/rendimiento.md](docs/rendimiento.md).
>
> **M4, entrega 1 ✅:** la GUI ya muestra los documentos.
> - Scroll continuo en el que solo se dibujan los tiles cercanos a la vista.
> - Un pool de render que descarta lo que deja de hacer falta.
> - Caché LRU de tiles con memoria acotada.
> - Zoom con atajos e ir a una página por número o etiqueta.
> - Abrir un archivo arrastrándolo o desde la línea de comandos.
>
> Ver el [ADR 0011](docs/adr/0011-arquitectura-del-visor.md).
>
> **Siguiente paso:** M4, entrega 2. Miniaturas y marcadores, rotación de la
> vista, archivos recientes y medir los objetivos de rendimiento.
>
> _Última actualización: 2026-12-22_

| Hito | Nombre | Estado | Versión |
|---|---|---|---|
| M0 | Fundaciones | ✅ | |
| M1 | Capa sintáctica (parser propio) | ✅ | |
| M2 | Modelo de documento | ✅ | |
| M3 | Renderizado v1 | ✅ | |
| M4 | Visor en la GUI | ⏳ | |
| M5 | Texto: extracción, búsqueda y selección | ⏳ | |
| M6 | Distribución Linux | ⏳ | **v0.1 "Visor"** |
| M7 | Escritura y guardado | ⏳ | |
| M8 | Operaciones de páginas | ⏳ | **v0.2 "Organizar"** |
| M9 | Anotaciones | ⏳ | |
| M10 | Formularios AcroForm | ⏳ | **v0.3 "Anotar"** |
| M11 | Seguridad: cifrado y contraseñas | ⏳ | |
| M12 | Optimización y compresión | ⏳ | **v0.4** |
| M13 | OCR | ⏳ | |
| M14 | Redacción segura | ⏳ | |
| M15 | Firmas digitales | ⏳ | **v0.5** |
| M16 | Edición de contenido | ⏳ | |
| M17 | Conversiones | ⏳ | |
| M18 | Windows y macOS | ⏳ | **v1.0** |

---

## M0 · Fundaciones ✅

**Objetivo:** un workspace con arquitectura, calidad y pruebas listas para crecer.

- [x] Workspace Cargo en capas: `pdfu-syntax`, `pdfu-document`, `pdfu-render`, `pdfu-app`, `pdfu-cli`, `pdfu-gui`
- [x] Lints del workspace: `unsafe_code = forbid`, clippy pedantic, `unwrap_used`
- [x] `rustfmt`, `.editorconfig`, `.gitattributes` (PDFs binarios)
- [x] `cargo-deny`: solo licencias permisivas y bloqueo de PDFium, MuPDF y Poppler
- [x] CI (GitHub Actions, Linux): fmt, clippy, tests, docs, deny y fuzzing
- [x] Lectura de la cabecera `%PDF-x.y`, con pruebas unitarias, proptest y fuzz target
- [x] `pdfu info <archivo>` (CLI) con pruebas de extremo a extremo
- [x] GUI iced: abrir un PDF y mostrar versión y tamaño (núcleo `pdfu-app` probado sin ventana)
- [x] Documentación: arquitectura, ADR 0001–0005, guía de contribución
- [x] Crear el repositorio remoto
- [x] Corregir el job de fuzzing (target musl del `cargo-fuzz` precompilado)
- [x] Ver la CI en verde en `main`, incluido el fuzzing

**Criterio de salida:** CI en verde en `main`.

## M1 · Capa sintáctica (parser propio) ✅

**Objetivo:** leer cualquier PDF real a nivel de objetos, sin pánicos y con
carga perezosa. Ver [ADR 0002](docs/adr/0002-parser-propio.md).

**Entrega 1 ✅**
- [x] Lexer: tokens, espacios y comentarios (§7.2), con los ejemplos de la norma como pruebas
- [x] Objetos: null, booleano, entero, real, string literal y hex, name (con `#xx`), array, diccionario, stream, referencia
- [x] Escritura de objetos en sintaxis PDF (`Display`), con prueba de propiedades de ida y vuelta
- [x] Objetos indirectos `n g obj … endobj` (tolera `endobj` ausente)
- [x] Streams: `/Length` directo o indirecto; recuperación buscando `endstream` si es incorrecto
- [x] Localizar `startxref` y leer el trailer
- [x] Tabla xref clásica
- [x] Actualizaciones incrementales: cadena `/Prev`, con fusión de trailers y protección ante ciclos
- [x] Resolución perezosa de objetos con caché compartible entre hilos y detección de ciclos
- [x] Tolerancia a basura antes de la cabecera (offsets relativos a `%PDF-`)
- [x] Límite de anidamiento contra desbordamiento de pila
- [x] Fuzz targets `parse_object` y `parse_file`, con los fixtures como corpus semilla
- [x] `pdfu objects <archivo> [-n N]`: volcado de objetos para depurar

**Entrega 2 ✅**
- [x] Filtros: Flate ([ADR 0006](docs/adr/0006-inflate-con-miniz-oxide.md)), LZW, ASCIIHex, ASCII85 y RunLength, con predictores PNG y TIFF. DCT, JPX, JBIG2 y CCITT se pasan sin decodificar
- [x] Límite de salida contra bombas de descompresión; tolerancia a streams truncados
- [x] LZW validado contra un vector de libtiff; fuzz target `decode_filters`
- [x] `pdfu stream <archivo> <n> [--raw]`

**Entrega 3 ✅**
- [x] Xref streams (PDF 1.5): `/W`, `/Index`, tipo por defecto y filtros con predictor
- [x] Cadenas `/Prev` que mezclan tablas clásicas y xref streams
- [x] Archivos híbridos (`/XRefStm`): el stream oculto completa las entradas libres u omitidas de la tabla
- [x] Entradas comprimidas (`XrefEntry::Compressed`); leerlas da un error explícito hasta la siguiente entrega

**Entrega 4 ✅**
- [x] Object streams (`/Type /ObjStm`), con caché de streams decodificados compartida entre hilos
- [x] Tolerancia: índice incorrecto en la xref (se busca por número) y cabecera más corta que `/N`
- [x] Ciclos a través de los filtros de un object stream detectados sin desbordar la pila

**Entrega 5 ✅**
- [x] Reconstrucción de la xref escaneando `n g obj` (sin mirar dentro de los streams) cuando `startxref` o la xref no sirven o falta `/Root`
- [x] Trailer reconstruido con los `trailer` y los xref streams encontrados; si falta `/Root`, se busca el catálogo, también dentro de object streams
- [x] Offsets incorrectos en una xref legible: cada objeto se busca en el escaneo
- [x] `File::is_recovered` y aviso en la CLI. Caso real resuelto: `startxref` desplazado tras convertir finales de línea

**Entrega 6 ✅**
- [x] Benchmarks con `criterion`: apertura, carga de todos los objetos y reconstrucción de PDFs de 1000 páginas (clásico y moderno), xref de 100 000 entradas y Flate. Ver [docs/rendimiento.md](docs/rendimiento.md)
- [x] Endurecer costes ante entrada hostil: la búsqueda de `endstream` del parser usa un índice calculado una vez (antes era cuadrática con muchos streams sin `endstream`)
- [x] Corpus externo de regresión (pdf.js y py-pdf, 1173 PDFs fijados a un commit): `scripts/corpus.sh` y job `corpus` en la CI
- [x] Tolerancias halladas con el corpus: cabecera ausente o ilegible, `/Root` directo, `58endobj`, objetos inexistentes como `null` (§7.3.10) y objetos declarados comprimidos que están sueltos

**Criterio de salida:** el 99 % o más del corpus se abre sin errores fatales y el fuzzing corre 15 minutos sin fallos.
✅ Cumplido el 2026-12-17: 1170 de 1173 (99,74 %), 0 pánicos; `parse_file` 15 min (181 000 ejecuciones) y el resto de targets sin fallos.

## M2 · Modelo de documento ✅

**Objetivo:** ver un PDF como documento: páginas, metadatos y estructura.

**Entrega 1 ✅**
- [x] Catálogo y árbol de páginas, con herencia de `Resources`, `MediaBox`, `CropBox` y `Rotate`
- [x] Número de páginas y geometría de cada una (`CropBox` recortado, rotación, `/UserUnit`)
- [x] Tolerancia a árboles rotos y búsqueda de `/Type /Page` como último recurso
- [x] `pdfu pages`, páginas en `pdfu info` y en la GUI; benchmark y fuzz target del documento

**Entrega 2 ✅**
- [x] Descifrado de solo lectura con el Standard Security Handler, revisiones 2 a 6: RC4 de 40 a 128 bits, AES-128 y AES-256, con filtros de cifrado (`/CF`, `/StmF`, `/StrF`, `/EFF`, `/Crypt`) y `/EncryptMetadata` ([ADR 0007](docs/adr/0007-descifrado.md))
- [x] Contraseñas de usuario y de propietario; SASLprep en R5/R6. La contraseña vacía se prueba sola
- [x] Un archivo sin la contraseña se abre igualmente para inspeccionarlo; `pdfu-document` pide la contraseña (`DocumentError::PasswordRequired`)
- [x] `pdfu --password` (o `PDFU_PASSWORD`), cifrado y permisos en `pdfu info`; petición de contraseña en la GUI
- [x] Fixtures cifrados por una implementación independiente (Python y OpenSSL) contrastada con poppler; contraseñas del corpus tomadas de pdf.js

**Entrega 3 ✅**
- [x] Metadatos: diccionario de información (PDFDocEncoding, UTF-16 y UTF-8; fechas PDF) y XMP básico con `roxmltree` ([ADR 0008](docs/adr/0008-metadatos-y-xmp.md)); vista combinada con prioridad del diccionario
- [x] `pdfu info` con metadatos y `--json` (páginas, metadatos y cifrado); título en la línea de estado de la GUI
- [x] Fixtures contrastados con `pdfinfo`; comparación con `pdfinfo` en todo el corpus; metadatos en el recorrido del corpus y en el fuzz target `open_document`

**Entrega 4 ✅**
- [x] Marcadores (outline): título, estilo, plegado y destino de cada uno, con tolerancia a ciclos, enlaces rotos y anidamiento excesivo (64 niveles)
- [x] Destinos explícitos (los 8 encuadres) y con nombre: árboles de nombres (`/Names /Dests`) y diccionario `/Dests` de PDF 1.1; acciones `GoTo`, `GoToR`, `URI`, `Launch`, `Named` y `JavaScript` (esta, sin ejecutar)
- [x] `pdfu outline` y `pdfu dests` (texto y `--json`); recuento de marcadores y destinos en `pdfu info` y el árbol completo en `pdfu info --json`
- [x] Contraste con poppler en todo el corpus (`pdftohtml -xml`, `pdfinfo -dests`); navegación en el recorrido del corpus y en el fuzz target `open_document`

**Entrega 5 ✅**
- [x] Parser de objetos tolerante, como pdf.js y poppler ([ADR 0009](docs/adr/0009-parser-tolerante.md)): dentro de diccionarios y arrays se saltan los tokens inválidos (nombres con espacios como `/Arial,Unicode MS`, `)` sueltos, `26  R` sin generación, números pegados a símbolos, dígitos hexadecimales inválidos) y una palabra clave estructural (`endobj`, `stream`…) o un `>>` dentro de un array cierra lo que quede abierto. Los objetos vacíos (`1 0 obj endobj`) son `null`. Se abren 2 de los 3 fatales del corpus
- [x] La xref se reconstruye también cuando el `/Pages` del catálogo no lleva a un diccionario, y un `/Kids` que apunta a un solo nodo se lee como un array de uno (casos del corpus)
- [x] Criterio de salida medido: número de páginas igual que `pdfinfo` en 1146 de 1148 archivos (oráculo solo en pruebas, sin enlazarlo); las 2 diferencias son a favor de pdfu

**Entrega 6 ✅**
- [x] Etiquetas de página (`/PageLabels`, §12.4.2) sobre un árbol de números (§7.9.7) que comparte el recorrido tolerante con el de nombres: romanos, letras, decimales, prefijos y `/St`; entradas inválidas descartadas y contadas
- [x] `pdfu pages` con columna de etiquetas y `--json`; rangos de etiquetas en `pdfu info` y `pdfu info --json`
- [x] Contraste con pypdf en todo el corpus (24 documentos, 304 de 304 páginas iguales); etiquetas en el recorrido del corpus y en el fuzz target `open_document`
- La GUI aún no muestra páginas sueltas: el indicador de página con su etiqueta pasa a M4

**Criterio de salida:** número de páginas y metadatos correctos en todo el corpus.
✅ Cumplido el 2026-12-18: páginas iguales que `pdfinfo` en 1146 de 1148 archivos y metadatos en 2196 de 2203 campos (las diferencias, a favor de pdfu o ambiguas; ver [docs/rendimiento.md](docs/rendimiento.md)); 0 pánicos en el corpus; `open_document` 15 min (182 670 ejecuciones) y `parse_file` 5 min sin fallos.

## M3 · Renderizado v1 ✅

**Objetivo:** convertir páginas en píxeles con buena fidelidad.

**Decisión:** adaptador de `hayro` (Rust puro, Apache-2.0 o MIT) detrás del puerto `PageRenderer` ([ADR 0010](docs/adr/0010-renderizado-con-hayro.md)). Se descartó por ahora el motor propio (intérprete, `tiny-skia`, `skrifa`): meses de trabajo para igualar lo que hayro ya hace. El puerto permite cambiar de motor sin tocar la GUI.

**Entrega 1 ✅**
- [x] `HayroRenderer`: el tamaño lo decide el modelo de `pdfu-document` (CropBox, rotación y `/UserUnit`) y el dibujo de hayro se escala para llenarlo; pánicos capturados; un análisis por documento; contraseña normalizada (SASLprep) entregada por `pdfu-syntax`
- [x] Lo que hayro aporta: content streams, fuentes Type1, TrueType, CFF y Type3 con CMaps, imágenes (JPEG, JPEG 2000, JBIG2, CCITT, inline), máscaras, transparencia, modos de fusión, sombreados y patrones
- [x] Páginas con CropBox ∩ MediaBox vacío: error explícito en lugar de una página en blanco
- [x] `pdfu render <archivo> --page N --dpi D -o salida.png`
- [x] Pruebas de regresión visual: PNG de referencia con tolerancia (`PDFU_UPDATE_REFERENCES=1` para regenerarlas) sobre el fixture `render.pdf`
- [x] `scripts/corpus.sh render` (también en CI): ≥99,5 % de páginas dibujadas y ningún tamaño distinto del modelo; comparación con poppler en todo el corpus

**Entrega 2 ✅**
- [x] Render de una región de la página (tiles) a escala arbitraria, para el visor de M4: `RenderRequest::with_region`, `PixelRect::tiles` y `page_pixel_size`; con regiones, la página puede medir hasta 2^20 px por lado. Los tiles cosidos reproducen la página entera (como mucho 1 nivel de diferencia)
- [x] Benchmarks de render (página sencilla y pesada, primer render y un tile a 400 %) y fuzz target `render_page`
- [x] Regresión visual del corpus: una huella por página (luminancia 8 × 8 y color 2 × 2) en `tests/render-fingerprints.tsv`, sin redistribuir los PDFs, comparada en CI por `scripts/corpus.sh render`

**Criterio de salida:** ≥99,5 % de las páginas del corpus dibujadas sin pánicos ni discrepancias de tamaño, pruebas visuales dentro de la tolerancia y regresión visual del corpus estable.
✅ Cumplido el 2026-12-18: 2306 de 2316 páginas (99,57 %), 0 pánicos, 0 discrepancias de tamaño; pruebas visuales y huellas del corpus idénticas en Windows y Linux (distancia máxima 0); `render_page` 11 min sin fallos. Las 10 páginas que no se dibujan son limitaciones de hayro documentadas en el [ADR 0010](docs/adr/0010-renderizado-con-hayro.md).

## M4 · Visor en la GUI ⏳

**Objetivo:** un visor fluido para el uso diario.

**Decisión:** el núcleo (`pdfu_app::viewer`) decide la maquetación, el zoom y qué tiles pedir; la GUI solo traduce. Los tiles se dibujan en un `RenderPool` con una cola que se sustituye entera ([ADR 0011](docs/adr/0011-arquitectura-del-visor.md)).

**Entrega 1 ✅**
- [x] Scroll continuo con virtualización: solo se crean widgets para las páginas cercanas a la vista y solo se dibujan los tiles visibles y la precarga
- [x] Pool de render (`pdfu_render::pool::RenderPool`) con prioridades: primero los tiles visibles, del centro hacia fuera, y luego la precarga. Cancela descartando de la cola lo que deja de hacer falta, porque hayro no interrumpe una página a medias ([ADR 0010](docs/adr/0010-renderizado-con-hayro.md))
- [x] Caché LRU de tiles con límite de memoria (256 MiB). Al cambiar el zoom, los tiles de la escala anterior se ven escalados hasta que llegan los nuevos
- [x] Zoom: ajustar al ancho, ajustar a la página y porcentajes del 10 % al 3200 %, anclado al centro de la vista. HiDPI a resolución nativa
- [x] Indicador de página con su etiqueta («iv (4 de 120)»); ir a una página por etiqueta o por número
- [x] Atajos de teclado: Ctrl+O, Ctrl+± y Ctrl+0/1/2 (página, 100 %, ancho), Inicio/Fin y RePág/AvPág
- [x] Abrir un archivo desde la línea de comandos (`pdfu-gui archivo.pdf`) o arrastrándolo a la ventana
- [x] Las páginas que el motor no puede dibujar muestran la causa en su lugar

**Entrega 2**
- [ ] Panel de miniaturas y panel de marcadores
- [ ] Rotación de la vista y archivos recientes
- [ ] Zoom con Ctrl + rueda del ratón
- [ ] Objetivos de rendimiento medidos: primera página en menos de 200 ms y scroll a 60 fps en un PDF de 1000 páginas

## M5 · Texto: extracción, búsqueda y selección ⏳

- [ ] Extracción de texto con posiciones (ToUnicode, codificaciones estándar)
- [ ] Orden de lectura básico (líneas y bloques)
- [ ] Búsqueda con resaltado y navegación entre resultados
- [ ] Selección y copia al portapapeles
- [ ] `pdfu text <archivo>`

## M6 · Distribución Linux → v0.1 "Visor" ⏳

- [ ] Workflow de release: binarios versionados y `CHANGELOG`
- [ ] Paquetes Flatpak (Flathub), AppImage y `.deb`
- [ ] Integración con el escritorio: `.desktop`, tipo MIME, iconos y miniaturizador de PDFs
- [ ] Informe de errores: logs con `tracing` a archivo y panic hook

## M7 · Escritura y guardado ⏳

- [ ] Serializador de objetos y xref (clásica y stream)
- [ ] Guardado completo con renumeración y eliminación de objetos huérfanos
- [ ] Guardado incremental (añade al final sin reescribir el archivo)
- [ ] Pruebas de ida y vuelta: abrir, guardar y reabrir da el mismo modelo, también en el corpus

## M8 · Operaciones de páginas → v0.2 "Organizar" ⏳

- [ ] Unir, dividir, extraer, borrar, reordenar, rotar e insertar páginas en blanco
- [ ] Imágenes → PDF
- [ ] CLI (`pdfu merge`, `split`, `rotate`…) y procesamiento por lotes
- [ ] GUI: reordenar miniaturas arrastrando y soltando
- [ ] Deshacer y rehacer (patrón *command* en `pdfu-app`)

## M9 · Anotaciones ⏳

- [ ] Renderizar anotaciones existentes (appearance streams)
- [ ] Crear: resaltado, subrayado, tachado, notas, tinta, formas y texto libre
- [ ] Generar appearance streams y editar o borrar anotaciones

## M10 · Formularios AcroForm → v0.3 "Anotar" ⏳

- [ ] Leer campos: texto, casillas, radio, listas y combos
- [ ] Rellenar y regenerar apariencias
- [ ] Aplanar formularios
- [ ] Fuera de alcance: XFA y JavaScript

## M11 · Seguridad: cifrado y contraseñas ⏳

El descifrado de lectura ya está hecho (M2).

- [ ] Cifrar al guardar (AES-256) y gestionar permisos
- [ ] Quitar la contraseña conocida

## M12 · Optimización y compresión → v0.4 ⏳

- [ ] Recomprimir imágenes (`image`, `jpeg-encoder`)
- [ ] Deduplicar objetos y eliminar los no usados
- [ ] Subconjuntos de fuentes (`subsetter`)
- [ ] Object streams y linearización (opcional)
- [ ] Filtro `/BrotliDecode` (leer y escribir) cuando su incorporación a ISO 32000 sea firme; ya aparece en 4 PDFs de prueba de pdf.js

## M13 · OCR ⏳

- [ ] OCR en Rust puro (`ocrs` / `rten`): capa de texto invisible bajo la imagen
- [ ] Detección de páginas escaneadas y procesamiento por lotes

## M14 · Redacción segura ⏳

- [ ] Eliminar de verdad el texto, los vectores y los píxeles de imagen dentro de un área (no solo taparlos)
- [ ] Buscar y redactar
- [ ] Verificación: el texto redactado no se puede extraer

## M15 · Firmas digitales → v0.5 ⏳

- [ ] Verificar firmas PAdES (`cms`, `x509-cert`)
- [ ] Firmar con un certificado PKCS#12 y añadir un sello de tiempo (TSA)

## M16 · Edición de contenido ⏳

- [ ] Editar texto existente (por línea y bloque, con reflujo limitado)
- [ ] Insertar, mover y reemplazar imágenes
- [ ] Añadir texto nuevo con fuentes incrustadas

## M17 · Conversiones ⏳

- [ ] PDF → imágenes, texto y Markdown
- [ ] PDF → DOCX (investigación: es el problema más difícil del producto)
- [ ] PDF/A: validar y convertir

## M18 · Windows y macOS → v1.0 ⏳

- [ ] CI con matriz de los tres sistemas
- [ ] Firma de código: Authenticode en Windows y notarización en macOS
- [ ] Instaladores MSI y dmg, y actualizaciones automáticas

---

## Transversal (en todos los hitos)

- **Rendimiento:** benchmarks en CI para detectar regresiones a partir de M1.
- **Seguridad:** los PDFs son entrada hostil. Fuzzing de cada parser, límites de memoria y recursión, sin `unsafe`.
- **Accesibilidad:** seguir el soporte de AccessKit en iced; navegación completa por teclado.
- **Internacionalización:** extraer los textos de la UI a Fluent (`fluent-rs`) antes de v0.1.
- **Cobertura:** `cargo-llvm-cov` en CI a partir de M1, con un objetivo de 80 % o más en `pdfu-syntax`.
