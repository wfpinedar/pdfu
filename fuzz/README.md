# Fuzzing

Cada parser de `pdfu-syntax` tiene un *fuzz target*. Solo funciona en Linux o
macOS con nightly:

```sh
cargo install cargo-fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run parse_header -- -max_total_time=60
```

Un fallo deja la entrada culpable en `fuzz/artifacts/<target>/`. Conviértela
en una prueba de regresión del crate antes de corregir el bug.
