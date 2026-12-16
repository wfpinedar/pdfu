# Fuzzing

Cada parser de `pdfu-syntax` tiene un *fuzz target*. Solo funciona en Linux o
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
| `parse_file` | `File::parse` y resolución de todos los objetos (semilla: `tests/fixtures/*.pdf`) |

Si `cargo fuzz` intenta compilar para `*-musl` (binarios precompilados),
añade `--target x86_64-unknown-linux-gnu`.

Un fallo deja la entrada culpable en `fuzz/artifacts/<target>/`. Conviértela
en una prueba de regresión del crate antes de corregir el bug.
