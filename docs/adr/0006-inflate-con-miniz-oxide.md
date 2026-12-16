# ADR 0006: Inflate con `miniz_oxide`; el resto de filtros, propios

- **Estado:** aceptado
- **Fecha:** 2026-12-16

## Contexto

Casi todos los streams de un PDF real usan `FlateDecode` (zlib/deflate), y
la siguiente entrega de M1 (xref streams) depende de él. Los demás filtros
estándar (LZW, ASCIIHex, ASCII85, RunLength y los predictores PNG/TIFF) son
pequeños y tienen particularidades propias de PDF, como `/EarlyChange` en
LZW o la tolerancia a datos truncados.

El ADR 0001 permite crates Rust puros de terceros si pasan `cargo-deny`.

## Decisión

- **Inflate:** `miniz_oxide` (Rust puro, `MIT OR Zlib OR Apache-2.0`, sin
  `unsafe` propio en el decodificador). Se usa su bucle de bajo nivel
  (`inflate::core::decompress`) para conservar los datos de un stream
  truncado y aplicar nuestro límite de salida.
- **Resto de filtros:** implementación propia en `pdfu-syntax::filter`.
- **Códecs de imagen** (DCT, JPX, JBIG2, CCITT): esta capa no los
  decodifica; la cadena se detiene y los entrega al renderizador (M3).

## Alternativas consideradas

- **Inflate propio:** es factible (unas 500 líneas), pero es código crítico
  ante entrada hostil y ya existe una implementación en Rust puro muy
  usada (el backend por defecto de `flate2`) y fuzzeada.
- **`flate2`:** envuelve `miniz_oxide` con una API de `Read`/`Write`; no
  aporta nada a esta capa y no expone cuántos bytes salieron antes de un error.
- **`zune-inflate`:** rápido, pero menos probado con datos dañados.

## Consecuencias

- ✅ Flate fiable desde el primer día; el esfuerzo se dedica a lo
  específico de PDF.
- ✅ Los demás filtros están bajo nuestro control, con pruebas de
  propiedades y fuzzing (`decode_filters`). LZW se valida además contra un
  vector generado por libtiff.
- ⚠️ El checksum Adler-32 no se valida, como en los visores habituales: muchos
  PDFs lo traen mal.
- Si algún día hiciera falta, `miniz_oxide` se puede sustituir sin tocar la
  API: solo lo usa `filter/flate.rs`.
