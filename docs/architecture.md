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
| `pdfu-render` | M3 | Puerto `PageRenderer`, geometría de páginas y tiles, y su adaptador de hayro ([ADR 0010](adr/0010-renderizado-con-hayro.md)); pool de render con cola sustituible (M4, [ADR 0011](adr/0011-arquitectura-del-visor.md)) |
| `pdfu-text` | M5 | Extracción de texto, búsqueda |
| `pdfu-write` | M7 | Serialización, guardado completo e incremental |
| `pdfu-ops` | M8 | Operaciones de páginas |
| `pdfu-annot` / `pdfu-forms` | M9–M10 | Anotaciones y formularios |
| `pdfu-crypt` | M11 | Cifrado al guardar |
| `pdfu-ocr` | M13 | OCR detrás de un puerto |

Un crate nuevo solo se crea cuando hace falta (no por adelantado) y su
dirección de dependencias se refleja en esta tabla.

## Concurrencia (M4)

- El hilo de la UI nunca bloquea. El documento se lee en un hilo propio y
  las páginas se dibujan en `pdfu_render::pool::RenderPool`.
- `Document` es `Clone` barato (bytes en `Arc<[u8]>`) para compartirlo entre hilos.
- El núcleo pide los tiles en orden de prioridad: primero los visibles,
  del centro hacia fuera, y luego la precarga. Cada petición **sustituye**
  la cola del pool, así que lo que deja de hacer falta se descarta sin
  dibujarse. Lo que ya está en marcha termina y el núcleo decide si le sirve
  (tiles de otro documento: no; de otra escala: sí, como respaldo).
- Los resultados vuelven a la interfaz por un canal que lee una suscripción
  de iced, en lotes, y entran al núcleo como `Action::TileRendered`.
- Ver el [ADR 0011](adr/0011-arquitectura-del-visor.md).

```text
 iced (hilo de UI)                          RenderPool (N hilos)
 ─────────────────                          ────────────────────
 scroll/resize/zoom ─► AppState::update ─► Effect::Render ─► submit (cola nueva)
                                                                   │
 Action::TileRendered ◄── suscripción ◄── canal ◄── deliver ◄── hayro
```

## Estrategia de pruebas

| Nivel | Dónde | Herramienta |
|---|---|---|
| Unitarias | `#[cfg(test)] mod tests` junto al código | `cargo test` |
| Propiedades | `crates/*/tests/*_properties.rs` | `proptest` |
| Integración | `crates/*/tests/` con `tests/fixtures/` | `cargo test` |
| Extremo a extremo (CLI) | `apps/pdfu-cli/tests/` | binario real con `CARGO_BIN_EXE_*` |
| Flujo de la app | `crates/pdfu-app/tests/` | shell mínimo sin ventana; con el pool y hayro reales en `viewer_pool.rs` |
| Fuzzing | `fuzz/` | `cargo-fuzz` (nightly, en CI) |
| Regresión visual | `crates/pdfu-render/tests/visual.rs` y huellas del corpus | PNG de referencia con tolerancia |
| Corpus real | `scripts/corpus.sh` | PDFs externos no versionados ([rendimiento.md](rendimiento.md)) |
| Rendimiento | `crates/*/benches/` | `criterion` ([rendimiento.md](rendimiento.md)) |
