# Arquitectura

## Capas

```text
 ┌──────────────────────┐   ┌──────────────────────┐
 │ apps/pdfu-gui (iced) │   │ apps/pdfu-cli (clap) │   Shells: E/S, ventanas, terminal
 └──────────┬───────────┘   └──────────┬───────────┘
            │                          │
 ┌──────────▼───────────┐              │
 │ crates/pdfu-app      │              │              Núcleo funcional: estado,
 │ Action → Effect      │              │              acciones y efectos (sin E/S)
 └──────────┬───────────┘              │
            │                          │
 ┌──────────▼──────────────────────────▼───┐
 │ crates/pdfu-render (puerto)             │          Contrato PageRenderer +
 │   └─ HayroRenderer (adaptador de hayro) │          implementaciones intercambiables
 └──────────┬──────────────────────────────┘
 ┌──────────▼──────────────────────────────┐
 │ crates/pdfu-document                    │          Documento, páginas, metadatos
 └──────────┬──────────────────────────────┘
 ┌──────────▼──────────────────────────────┐
 │ crates/pdfu-syntax                      │          Bytes → objetos PDF
 └─────────────────────────────────────────┘
```

### Reglas

1. **Las dependencias solo apuntan hacia abajo.** `pdfu-syntax` no conoce
   documentos y `pdfu-document` no conoce la GUI. Un crate nunca depende de
   uno de su misma capa o de una superior.
2. **`pdfu-syntax` no hace E/S.** Recibe `&[u8]` y es determinista, así se
   puede probar y hacer fuzzing.
3. **La lógica de la aplicación es una función pura**:
   `AppState::update(Action) -> Effect`. La GUI solo dibuja el estado, traduce
   eventos en `Action` y ejecuta `Effect`. Toda la lógica se prueba sin
   ventana (ver `crates/pdfu-app/tests/open_flow.rs`).
4. **Los motores van detrás de puertos (traits).** Cambiar de renderizador
   (u OCR, u otro componente) no toca la GUI ([ADR 0004](adr/0004-capas-y-puertos.md)).
5. **Errores tipados en las bibliotecas** (`thiserror`, enums
   `#[non_exhaustive]` con contexto: offset y ruta). `anyhow` solo en los
   binarios.
6. **Sin `unsafe`** (`forbid` en todo el workspace) **y sin pánicos con entrada
   externa.** Un PDF es entrada hostil.
7. **Sin dependencias en C/C++** ([ADR 0001](adr/0001-rust-puro.md)); lo vigila `cargo-deny`.

## Crates previstos

| Crate | Hito | Responsabilidad |
|---|---|---|
| `pdfu-syntax` | M0–M2 | Lexer, objetos (parser tolerante, [ADR 0009](adr/0009-parser-tolerante.md)), xref, filtros, recuperación, descifrado ([ADR 0007](adr/0007-descifrado.md)) |
| `pdfu-document` | M2 | Árbol de páginas, metadatos ([ADR 0008](adr/0008-metadatos-y-xmp.md)), marcadores, destinos y etiquetas de página |
| `pdfu-render` | M3 | Puerto `PageRenderer`, geometría de páginas y tiles, y su adaptador de hayro ([ADR 0010](adr/0010-renderizado-con-hayro.md)) |
| `pdfu-text` | M5 | Extracción de texto, búsqueda |
| `pdfu-write` | M7 | Serialización, guardado completo e incremental |
| `pdfu-ops` | M8 | Operaciones de páginas |
| `pdfu-annot` / `pdfu-forms` | M9–M10 | Anotaciones y formularios |
| `pdfu-crypt` | M11 | Cifrado al guardar |
| `pdfu-ocr` | M13 | OCR detrás de un puerto |

Un crate nuevo solo se crea cuando hace falta (no por adelantado) y su
dirección de dependencias se refleja en esta tabla.

## Concurrencia (a partir de M4)

- El hilo de la UI nunca bloquea: toda la E/S y el renderizado van en tareas o hilos de trabajo.
- `Document` es `Clone` barato (bytes en `Arc<[u8]>`) para compartirlo entre hilos.
- Las peticiones de render llevan prioridad (página visible > adyacentes > miniaturas) y se pueden cancelar.

## Estrategia de pruebas

| Nivel | Dónde | Herramienta |
|---|---|---|
| Unitarias | `#[cfg(test)] mod tests` junto al código | `cargo test` |
| Propiedades | `crates/*/tests/*_properties.rs` | `proptest` |
| Integración | `crates/*/tests/` con `tests/fixtures/` | `cargo test` |
| Extremo a extremo (CLI) | `apps/pdfu-cli/tests/` | binario real con `CARGO_BIN_EXE_*` |
| Flujo de la app | `crates/pdfu-app/tests/` | shell mínimo sin ventana |
| Fuzzing | `fuzz/` | `cargo-fuzz` (nightly, en CI) |
| Regresión visual | M3 | PNG de referencia con tolerancia |
| Corpus real | `scripts/corpus.sh` | PDFs externos no versionados ([rendimiento.md](rendimiento.md)) |
| Rendimiento | `crates/*/benches/` | `criterion` ([rendimiento.md](rendimiento.md)) |
