# pdfu

Utilidad PDF de escritorio (ver, organizar, anotar, rellenar, firmar…) escrita
en **Rust puro**: Rápida, segura en memoria y pensada primero para **Linux** algún dia multiplataforma.

> **Estado:** hitos M0 a M3 terminados y M4 en curso.
> - Lee PDFs reales, también cifrados o dañados.
> - Muestra sus páginas, metadatos, marcadores, destinos y etiquetas de
>   página.
> - Dibuja las páginas con `hayro`; `pdfu render` las guarda en PNG.
> - La GUI es ya un visor con scroll continuo, zoom y navegación por
>   páginas.
> Progreso detallado en [ROADMAP.md](ROADMAP.md).

## Estructura

```text
crates/
  pdfu-syntax/     bytes → objetos PDF (parser propio)
  pdfu-document/   documento: páginas, metadatos, marcadores, etiquetas
  pdfu-render/     renderizado: puerto PageRenderer y adaptador de hayro
  pdfu-app/        núcleo de la app: estado, acciones y efectos (sin GUI)
apps/
  pdfu-cli/        binario `pdfu`
  pdfu-gui/        aplicación de escritorio (iced)
tests/fixtures/    PDFs de prueba compartidos
fuzz/              fuzz targets (cargo-fuzz)
scripts/           comprobaciones locales y corpus externo
docs/              arquitectura, decisiones (ADR) y rendimiento
```

## Requisitos

- Rust 1.92 o superior (`rustup update stable`).
- Linux: nada más (X11 o Wayland). El diálogo de archivos usa el portal XDG.

## Uso

```sh
cargo run -p pdfu-gui                          # aplicación de escritorio
cargo run --release -p pdfu-gui -- archivo.pdf # abre un PDF al arrancar
cargo run -p pdfu-cli -- info archivo.pdf      # CLI: metadatos, versión, páginas, cifrado
cargo run -p pdfu-cli -- info --json archivo.pdf   # lo mismo en JSON
cargo run -p pdfu-cli -- pages archivo.pdf     # etiqueta, tamaño y rotación de cada página
cargo run -p pdfu-cli -- outline archivo.pdf   # marcadores y adónde lleva cada uno
cargo run -p pdfu-cli -- dests archivo.pdf     # destinos con nombre
cargo run -p pdfu-cli -- render archivo.pdf -p 2 --dpi 150 -o p2.png   # dibuja una página
cargo run -p pdfu-cli -- --password X info cifrado.pdf   # PDFs con contraseña
scripts/check.sh                               # comprobaciones de la CI en local
```

## Documentación

- [Hoja de ruta e hitos](ROADMAP.md)
- [Arquitectura](docs/architecture.md)
- [Decisiones (ADR)](docs/adr/)
- [Rendimiento: benchmarks y corpus](docs/rendimiento.md)
- [Guía de contribución](CONTRIBUTING.md)
