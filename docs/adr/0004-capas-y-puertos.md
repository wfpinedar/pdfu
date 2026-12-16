# ADR 0004: Arquitectura en capas, núcleo funcional y motores detrás de puertos

- **Estado:** aceptado
- **Fecha:** 2026-12-15

## Contexto

El producto crecerá durante años y algunos componentes (renderizado, OCR,
conversión) pueden cambiar de implementación. La GUI es la parte más difícil
de probar.

## Decisión

1. **Capas** con dependencias solo hacia abajo: syntax → document → render → app → shells ([architecture.md](../architecture.md)).
2. **Núcleo funcional, shell imperativo:** `pdfu-app` expone `AppState::update(Action) -> Effect` sin E/S. La GUI y la CLI ejecutan los efectos.
3. **Puertos y adaptadores:** cada motor intercambiable es un trait (`PageRenderer` es el primero) y sus implementaciones son adaptadores. **La elección del primer motor de render se aplaza al inicio de M3**, con un ADR propio.

## Alternativas consideradas

- **Lógica dentro de la GUI (`update` de iced):** obliga a probar con ventanas y acopla la app al toolkit.
- **Usar un motor directamente, sin trait:** más simple hoy, pero cambiarlo luego obliga a reescribir.

## Consecuencias

- ✅ La lógica se prueba sin ventana, disco ni hilos; cambiar de toolkit o de motor queda acotado.
- ⚠️ Algo más de código de plumbing (acciones y efectos explícitos).
