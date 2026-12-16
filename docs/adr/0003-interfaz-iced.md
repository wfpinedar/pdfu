# ADR 0003: Interfaz gráfica con iced

- **Estado:** aceptado
- **Fecha:** 2026-12-15

## Contexto

Hace falta un toolkit de escritorio en Rust puro, con buen rendimiento
gráfico (miles de tiles de página) y buen soporte en Linux, sin depender de un
navegador embebido.

## Decisión

Usar **iced 0.14** (MIT, render por GPU con wgpu y alternativa por CPU con
tiny-skia). Su arquitectura Elm (estado → mensaje → actualización → vista)
encaja con el núcleo funcional de `pdfu-app` ([ADR 0004](0004-capas-y-puertos.md)).
Es además la base del escritorio COSMIC de System76, lo que asegura buen
soporte en Wayland y X11.

## Alternativas consideradas

- **Tauri:** muy productivo, pero la UI es web (WebKitGTK en Linux): no es Rust puro y añade un IPC para los bitmaps.
- **Slint:** buen diseño declarativo, pero su licencia es GPLv3, "royalty-free" con condiciones o comercial.
- **egui:** inmediato y sencillo, pero menos adecuado para una app documental compleja y con aspecto pulido.
- **GPUI (Zed):** muy rápido, pero su ecosistema y documentación son jóvenes.

## Consecuencias

- ✅ Rust puro, GPU, buen encaje arquitectónico.
- ⚠️ La API de iced cambia entre versiones menores. Mitigación: versión fijada e iced aislado en `apps/pdfu-gui` (el núcleo no depende de él).
- ⚠️ Accesibilidad todavía limitada (seguir el soporte de AccessKit).
