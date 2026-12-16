# ADR 0002: Capa sintáctica propia (`pdfu-syntax`)

- **Estado:** aceptado
- **Fecha:** 2026-12-15

## Contexto

Todo lo demás se apoya en la lectura de objetos PDF: render, texto, edición y
guardado. Una utilidad tipo Nitro necesita, además de leer, **modificar y
guardar** (también de forma incremental), conservar offsets para diagnosticar
y tolerar archivos dañados.

## Decisión

Escribir un parser propio en `pdfu-syntax`, diseñado desde el principio para:
- carga perezosa (abrir 1000 páginas sin parsear todo),
- errores con offset exacto y sin pánicos,
- recuperación de xref rotas,
- convivir con un futuro escritor (`pdfu-write`) que haga guardado incremental.

## Alternativas consideradas

- **`lopdf`:** lee y escribe, pero carga el documento entero en memoria y tolera poco los archivos rotos.
- **`hayro-syntax`:** de muy buena calidad, pero orientado a solo lectura para el render; no cubre la edición.
- **`pdf` (pdf-rs):** API basada en tipos, poco mantenido.

## Consecuencias

- ✅ El modelo se ajusta exactamente a lectura más escritura incremental.
- ✅ Es el componente más fácil de probar a fondo (fuzzing y proptest) y conviene dominarlo.
- ⚠️ Hito M1 de varias semanas antes de ver resultados visuales.
- Si en M3 se elige un adaptador como `hayro` para el render, este parse por partida doble los bytes. Es aceptable: el parser propio sigue haciendo falta para editar.
