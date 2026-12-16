# Hoja de ruta

Seguimiento de hitos de **pdfu**. Se abordan en orden; cada uno termina con
algo demostrable (CLI o GUI) y cumpliendo la *Definition of Done* de
[CONTRIBUTING.md](CONTRIBUTING.md#definition-of-done).

**Leyenda:** ✅ hecho · 🚧 en curso · ⏳ pendiente · 🔀 decisión pendiente

## Dónde estamos

> **Hito actual: M1, Capa sintáctica (🚧).** M0 cerrado con la CI en verde.
> Entregas 1 a 5 de M1 hechas: se leen PDFs modernos de punta a punta y se
> recuperan los que tienen la xref rota. Con 66 PDFs reales: 62 se leen
> enteros (uno de ellos reconstruido), 3 están cifrados (M2) y 1 no es un
> PDF. **Siguiente entrega:** benchmarks y corpus externo, para cerrar M1.
>
> **Siguiente: M2, Modelo de documento.**
>
> _Última actualización: 2026-12-16_

| Hito | Nombre | Estado | Versión |
|---|---|---|---|
| M0 | Fundaciones | ✅ | |
| M1 | Capa sintáctica (parser propio) | 🚧 | |
| M2 | Modelo de documento | ⏳ | |
| M3 | Renderizado v1 | ⏳ 🔀 | |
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

## M1 · Capa sintáctica (parser propio) 🚧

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

**Entregas siguientes**
- [ ] Benchmarks con `criterion` (archivo de 1000 páginas, xref grande)
- [ ] Endurecer costes ante entrada hostil: la búsqueda de `endstream` del parser es cuadrática si muchos streams no lo tienen (el escaneo de recuperación ya es lineal)
- [ ] Corpus externo de regresión (pdf.js, PDFs rotos) con un script de descarga no versionado

**Criterio de salida:** el 99 % o más del corpus se abre sin errores fatales y el fuzzing corre 15 minutos sin fallos.

## M2 · Modelo de documento ⏳

**Objetivo:** ver un PDF como documento: páginas, metadatos y estructura.

- [ ] Catálogo y árbol de páginas, con herencia de `Resources`, `MediaBox`, `CropBox` y `Rotate`
- [ ] Número de páginas y geometría de cada una
- [ ] Metadatos: diccionario Info y XMP básico
- [ ] Marcadores (outline), destinos y árboles de nombres
- [ ] Descifrado de solo lectura (Standard Security Handler: RC4 y AES-128/256 con RustCrypto). Muchos PDFs reales usan contraseña vacía
- [ ] `pdfu info` ampliado: páginas, metadatos y marcadores (salida de texto y `--json`)

**Criterio de salida:** número de páginas y metadatos correctos en todo el corpus.

## M3 · Renderizado v1 ⏳ 🔀

**Objetivo:** convertir páginas en píxeles con buena fidelidad.

🔀 **Decisión al empezar (ADR nuevo).** El renderizador va detrás del puerto `PageRenderer` ([ADR 0004](docs/adr/0004-capas-y-puertos.md)):
- **a) Motor propio** sobre nuestro parser: intérprete del content stream, `tiny-skia` para rasterizar, `skrifa` para fuentes y `zune-jpeg` para imágenes. Control total, pero meses de trabajo.
- **b) Adaptador de `hayro`** (Rust puro, MIT/Apache): visor rápido ya; se puede reemplazar después sin tocar la GUI.

Entregables:
- [ ] Intérprete del content stream: estado gráfico, caminos, recortes y colores (Device, ICC básico)
- [ ] Texto: fuentes Type1, TrueType, CFF y Type3; codificaciones y CMaps
- [ ] Imágenes: inline y XObject, máscaras, JPEG
- [ ] Transparencia y modos de fusión básicos
- [ ] Render por tiles, a escala arbitraria
- [ ] Pruebas de regresión visual: PNG de referencia con tolerancia
- [ ] `pdfu render <archivo> --page N --dpi D -o salida.png`

**Criterio de salida:** las páginas del corpus de regresión visual coinciden con la referencia dentro de la tolerancia.

## M4 · Visor en la GUI ⏳

**Objetivo:** un visor fluido para el uso diario.

- [ ] Scroll continuo con virtualización (solo se renderizan las páginas visibles)
- [ ] Hilo o pool de render con cancelación y prioridades, más caché LRU de tiles con límite de memoria
- [ ] Zoom (ajustar al ancho o a la página, porcentajes) y rotación de la vista
- [ ] Panel de miniaturas y panel de marcadores
- [ ] Atajos de teclado (Ctrl+O, Ctrl+±, Inicio/Fin, etc.) y archivos recientes
- [ ] Abrir un archivo desde la línea de comandos y arrastrando y soltando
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

- [ ] Cifrar al guardar (AES-256) y gestionar permisos
- [ ] Quitar la contraseña conocida

## M12 · Optimización y compresión → v0.4 ⏳

- [ ] Recomprimir imágenes (`image`, `jpeg-encoder`)
- [ ] Deduplicar objetos y eliminar los no usados
- [ ] Subconjuntos de fuentes (`subsetter`)
- [ ] Object streams y linearización (opcional)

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
