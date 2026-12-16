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
