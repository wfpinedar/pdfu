# ADR 0008: Metadatos: decodificación propia y XMP con `roxmltree`

- **Estado:** aceptado
- **Fecha:** 2026-12-17

## Contexto

Un PDF guarda sus metadatos en dos sitios:

- **El diccionario de información** (`/Info` del trailer, §14.3.3). Usa
  strings de texto, que pueden estar en PDFDocEncoding, UTF-16BE con BOM o,
  desde PDF 2.0, UTF-8 con BOM (§7.9.2.2), y fechas en el formato
  `D:AAAAMMDDHHmmSSOHH'mm` (§7.9.4).
- **Un paquete XMP** (`/Metadata` del catálogo, §14.3.2). Es XML con RDF.
  PDF 2.0 desaconseja el diccionario de información y deja el XMP como
  fuente principal.

Los escritores reales se saltan la norma a menudo: fechas sin apóstrofos o
sin `D:`, zonas incompletas, NUL al final de los strings, XMP con basura
antes del XML o con prefijos de espacio de nombres sin declarar.

El ADR 0001 permite crates Rust puros de terceros si pasan `cargo-deny`.

## Decisión

- **Texto y fechas:** implementación propia en `pdfu-document`. La tabla
  de PDFDocEncoding (anexo D) y el formato de fecha son pequeños y
  específicos de PDF; no hay un crate que los cubra con la tolerancia que
  hace falta.
  - `decode_text_string` nunca falla: los bytes que no forman texto válido
    se sustituyen por U+FFFD.
  - `PdfDate::parse_pdf` es tolerante, como pdf.js: componentes opcionales,
    apóstrofos opcionales, basura tras la fecha ignorada y zona ilegible
    descartada. Una fecha sin zona no se convierte a UTC: se muestra sin
    zona (poppler supone UTC).
  - `PdfDate::parse_iso8601` es estricto, porque XMP sí suele cumplir.
- **XML:** [`roxmltree`](https://crates.io/crates/roxmltree) (Rust puro,
  `MIT OR Apache-2.0`, `forbid(unsafe_code)`; solo depende de `memchr`). Es
  de solo lectura, basta para extraer propiedades y limita los nodos
  (200 000), lo que protege ante paquetes hostiles. Las DTD se aceptan para no rechazar
  paquetes reales, pero `roxmltree` no resuelve entidades externas.
- **Qué se extrae del XMP:** solo las propiedades que tienen equivalente en
  el diccionario de información (`dc:title`, `dc:creator`,
  `dc:description`, `dc:subject` / `pdf:Keywords`, `pdf:Producer`,
  `xmp:CreatorTool`, las fechas) y la conformidad PDF/A (`pdfaid`). Se
  aceptan las dos formas de RDF habituales: elemento hijo y atributo
  abreviado, y los contenedores `rdf:Alt` (preferido `x-default`), `rdf:Seq`
  y `rdf:Bag`. El paquete completo queda disponible en `Xmp::packet`.
- **Vista combinada:** `Metadata` da prioridad al diccionario de
  información y usa el XMP para lo que falte. Así, lo que está en el
  diccionario coincide con `pdfinfo`, que solo lee el diccionario. Un XMP
  ilegible no impide abrir el documento: queda en `Metadata::xmp_error`.
- **Lectura perezosa:** los metadatos se leen la primera vez que se piden y
  se comparten entre clones de `Document` (`OnceLock`).

## Alternativas consideradas

- **`quick-xml`:** más rápido y en streaming, pero obliga a llevar a mano
  el estado de los espacios de nombres. Para paquetes de pocos KiB la
  velocidad no importa y el árbol de `roxmltree` simplifica el código.
- **`xmltree` / `minidom`:** menos usados o arrastran más dependencias.
- **XMP como fuente principal** (pdf.js lo hace para el título, con
  `dc:title`): se descarta para que la salida sea comparable con la de
  `pdfinfo`, que es el oráculo de las pruebas.
- **Analizar RDF completo** (`rdf:resource`, `rdf:parseType`, alias de
  propiedades): no aporta nada a los campos que se muestran.

## Consecuencias

- Una dependencia más, pequeña y sin `unsafe` (`memchr` ya estaba en el
  árbol de dependencias).
- En el corpus de pdf.js, los campos del diccionario de información
  coinciden con `pdfinfo` en 2185 de 2195; las diferencias son a favor de
  pdfu (un título cifrado que poppler no descifra, NUL finales) o casos
  ambiguos documentados en [rendimiento.md](../rendimiento.md).
- Los XMP con prefijos sin declarar (XML inválido) no se leen: 2 en el
  corpus. Si se vuelven frecuentes, se puede añadir una pasada que declare
  los prefijos conocidos.
