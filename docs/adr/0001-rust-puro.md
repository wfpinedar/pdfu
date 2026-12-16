# ADR 0001: Solo Rust puro, sin motores PDF en C/C++

- **Estado:** aceptado
- **Fecha:** 2026-12-15

## Contexto

Los motores PDF maduros (PDFium, MuPDF, Poppler) están escritos en C/C++. Dan
fidelidad inmediata, pero traen seguridad de memoria de C ante entrada hostil,
builds multiplataforma complicados y, en el caso de MuPDF y Poppler, licencias
copyleft (AGPL y GPL).

## Decisión

Todo el código del producto y sus dependencias serán **Rust puro**. Se acepta
desarrollar desde cero lo que no exista con calidad suficiente.

Se hace cumplir con:
- `unsafe_code = "forbid"` en todos los crates del workspace.
- `cargo-deny`: lista de licencias permisivas y bloqueo explícito de
  `pdfium-render`, `mupdf`, `mupdf-sys` y `poppler-rs`.

## Alternativas consideradas

- **PDFium:** el más compatible y con licencia BSD, pero es C++, no es thread-safe y hay que distribuir el binario aparte.
- **MuPDF:** el más rápido, pero AGPL (o licencia comercial) y en C.
- **Poppler:** GPL y en C++.

## Consecuencias

- ✅ Seguridad de memoria de punta a punta, builds con un simple `cargo build`, sin problemas de licencias.
- ✅ Control total para editar y guardar (lo que un motor de solo lectura no da).
- ⚠️ Mucho más trabajo, sobre todo en renderizado (fuentes, imágenes JBIG2/JPX, transparencia) y conversiones.
- ⚠️ La fidelidad inicial será menor; se mitiga con un corpus de regresión visual (M3).
- Se pueden usar crates Rust puros de terceros (`hayro`, `tiny-skia`, `skrifa`, RustCrypto…) si pasan `cargo-deny`.
