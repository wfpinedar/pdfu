# Guía de contribución

## Flujo de trabajo

- **Trunk-based:** `main` siempre está en verde. Cada cambio va en una rama corta (`m1/lexer`, `fix/xref-offset`) y entra por PR con la CI en verde.
- **Commits:** [Conventional Commits](https://www.conventionalcommits.org/es/) con el crate como ámbito:
  `feat(syntax): parse xref streams`, `fix(gui): …`, `test(document): …`, `docs(adr): …`.
- **Un PR, una idea.** Mejor varios PRs pequeños que uno enorme.

## Antes de abrir un PR

```sh
scripts/check.sh          # fmt, clippy, tests, docs (lo mismo que la CI)
scripts/check.sh --full   # además cargo-deny
```

En Windows se puede ejecutar desde Git Bash o WSL.

Si el cambio toca el parser o los filtros, pasa también el corpus externo y
compara los benchmarks con `main` (ver [docs/rendimiento.md](docs/rendimiento.md)):

```sh
scripts/corpus.sh fetch && scripts/corpus.sh run
cargo bench -p pdfu-syntax
```

## Definition of Done

Un cambio (y por extensión un hito) está terminado cuando:

1. **Pruebas:** hay pruebas unitarias del comportamiento nuevo y de sus casos de error. Si toca un parser, también una prueba de propiedades y un fuzz target. Si corrige un bug, primero una prueba que lo reproduzca.
2. **Calidad:** `scripts/check.sh` pasa sin avisos (clippy pedantic incluido).
3. **Documentación:** todo lo público tiene doc comment, con `# Errors` si devuelve `Result`.
4. **Arquitectura:** respeta las reglas de [docs/architecture.md](docs/architecture.md). Una decisión difícil de revertir lleva un ADR en `docs/adr/` (copiar [0000-plantilla.md](docs/adr/0000-plantilla.md)).
5. **Seguimiento:** se marcan las casillas en [ROADMAP.md](ROADMAP.md), se actualiza "Dónde estamos" si cambia el hito y se añade una entrada a [CHANGELOG.md](CHANGELOG.md).

## Convenciones de código

- **Idiomas:**
  - Identificadores y mensajes de error de las bibliotecas en inglés (convención del ecosistema).
  - Comentarios, documentación y textos de la interfaz en español. La UI pasará a Fluent para i18n.
  - Los encabezados estándar de rustdoc (`# Errors`, `# Examples`, `# Panics`) van en inglés porque clippy los reconoce así.
- **Errores:** `thiserror` en las bibliotecas, con enums `#[non_exhaustive]` y contexto (offset, ruta). `anyhow` solo en `apps/`.
- **Pánicos:** prohibidos ante entrada externa. Nada de `unwrap()` en producción; `expect("motivo")` solo para invariantes internas demostrables.
- **`unsafe`:** prohibido (`forbid`). Si alguna vez fuera imprescindible, requiere un ADR.
- **Dependencias:** solo Rust puro y con licencia permisiva (ver `deny.toml`). Cada dependencia nueva se justifica en el PR.

## Fixtures

Los PDFs de prueba pequeños van en `tests/fixtures/`, documentados en su
[README](tests/fixtures/README.md). No se editan a mano: se regeneran o se
añaden nuevos.
