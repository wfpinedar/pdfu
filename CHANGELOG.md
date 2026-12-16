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

### Corregido
- CI: el job de fuzzing compilaba para `x86_64-unknown-linux-musl` (target por defecto del `cargo-fuzz` precompilado), incompatible con AddressSanitizer. Ahora usa el target del host y guarda como artefacto las entradas que provoquen fallos.
