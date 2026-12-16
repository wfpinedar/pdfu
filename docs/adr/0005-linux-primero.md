# ADR 0005: Linux primero

- **Estado:** aceptado
- **Fecha:** 2026-12-15

## Contexto

Distribuir en Windows y macOS exige certificados de firma de código
(Authenticode, Apple Developer y notarización), instaladores específicos y una
CI con matriz de tres sistemas. Es coste y fricción antes de tener producto.

## Decisión

La plataforma objetivo hasta v0.5 es **Linux** (x86_64 y aarch64; Wayland y
X11). La CI y `cargo-deny` evalúan solo targets Linux. Windows y macOS se
abordan en M18.

## Consecuencias

- ✅ Sin firma de código y un solo sistema que probar y empaquetar (Flatpak, AppImage, `.deb`).
- ✅ El código sigue siendo portable: todo es Rust puro, iced y rfd son multiplataforma, y se puede desarrollar desde Windows (o WSL).
- ⚠️ Riesgo de suposiciones propias de Linux (rutas, fuentes del sistema). Mitigación: usar `std::path` y no codificar rutas a mano; revisarlo en M18.
