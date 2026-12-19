# Fuzzing

Cada parser de `pdfu-syntax`, el modelo de documento y el renderizado tienen
un *fuzz target*. Solo funciona en Linux o
macOS con nightly:

```sh
cargo install cargo-fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run parse_header -- -max_total_time=60
```

| Target | Qué ejercita |
|---|---|
| `parse_header` | Cabecera `%PDF-x.y` |
| `parse_object` | Lexer y parser; ida y vuelta `Display` → parse |
| `parse_file` | `File::parse`, resolución de todos los objetos y decodificación de sus streams (semilla: `tests/fixtures/*.pdf`) |
| `decode_filters` | Cada filtro (Flate, LZW, ASCIIHex, ASCII85, RunLength) con parámetros de predictor variados |
| `open_document` | `Document`: páginas, metadatos, marcadores, destinos y etiquetas de página |
| `render_page` | `HayroRenderer`: las 3 primeras páginas a 64 px y una región de cada una. Los pánicos de hayro se toleran (el adaptador los captura, ADR 0010) y cada ubicación nueva se anota; los de pdfu son fallos |

Si `cargo fuzz` intenta compilar para `*-musl` (binarios precompilados),
añade `--target x86_64-unknown-linux-gnu`.

Un fallo deja la entrada culpable en `fuzz/artifacts/<target>/`. Conviértela
en una prueba de regresión del crate antes de corregir el bug.
