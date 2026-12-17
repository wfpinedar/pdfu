#!/usr/bin/env bash
# Corpus externo de regresión: PDFs reales que no se versionan.
#
# Uso: scripts/corpus.sh fetch    descarga el corpus en corpus/ (unos 160 MB)
#      scripts/corpus.sh run      lo recorre y exige el criterio de salida de M1
#
# Las fuentes están fijadas a un commit para que los resultados sean
# reproducibles. Sus licencias son las de cada proyecto: por eso no se
# redistribuyen aquí. Ver docs/rendimiento.md.
set -euo pipefail
cd "$(dirname "$0")/.."

CORPUS_DIR="${CORPUS_DIR:-corpus}"
# Porcentaje mínimo de archivos que deben abrirse sin error fatal.
MIN_OPEN_PERCENT="${MIN_OPEN_PERCENT:-99}"

# nombre | repositorio | commit | rutas (sparse checkout)
SOURCES=(
  "pdfjs|https://github.com/mozilla/pdf.js|79cabe3657648676ceaeb76d3677fd1abff73e77|/test/pdfs/*.pdf"
  "py-pdf|https://github.com/py-pdf/sample-files|ef81aaf7595f8662f063375a9cd5cb6671ffb295|*.pdf"
)

fetch() {
  mkdir -p "$CORPUS_DIR"
  for source in "${SOURCES[@]}"; do
    IFS='|' read -r name url commit paths <<< "$source"
    local dir="$CORPUS_DIR/$name"
    if [[ -d "$dir/.git" ]] && [[ "$(git -C "$dir" rev-parse HEAD)" == "$commit" ]]; then
      echo "$name: ya está en $commit"
      continue
    fi
    echo "$name: descargando $url@$commit"
    rm -rf "$dir"
    git init -q "$dir"
    git -C "$dir" remote add origin "$url"
    git -C "$dir" sparse-checkout set --no-cone "$paths"
    git -C "$dir" fetch -q --depth 1 --filter=blob:none origin "$commit"
    git -C "$dir" checkout -q FETCH_HEAD
  done
  echo "PDFs en $CORPUS_DIR: $(find "$CORPUS_DIR" -name '*.pdf' -not -path '*/.git/*' | wc -l)"
}

run() {
  if [[ ! -d "$CORPUS_DIR" ]]; then
    echo "No hay corpus en $CORPUS_DIR: ejecuta primero 'scripts/corpus.sh fetch'." >&2
    exit 1
  fi
  cargo run --release --locked -p pdfu-document --example corpus -- \
    --min-open-percent "$MIN_OPEN_PERCENT" "$CORPUS_DIR"
}

case "${1:-}" in
  fetch) fetch ;;
  run) run ;;
  *) sed -n '2,9p' "$0"; exit 2 ;;
esac
