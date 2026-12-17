#!/usr/bin/env bash
# Corpus externo de regresión: PDFs reales que no se versionan.
#
# Uso: scripts/corpus.sh fetch    descarga el corpus en corpus/ (unos 160 MB)
#      scripts/corpus.sh run      lo recorre y exige el criterio de salida de M1
#
# Los PDFs cifrados se abren con las contraseñas del manifiesto de pruebas de
# pdf.js y con las de PASSWORDS (publicadas en las pruebas de cada proyecto).
#
# Las fuentes están fijadas a un commit para que los resultados sean
# reproducibles. Sus licencias son las de cada proyecto: por eso no se
# redistribuyen aquí. Ver docs/rendimiento.md.
set -euo pipefail
cd "$(dirname "$0")/.."

CORPUS_DIR="${CORPUS_DIR:-corpus}"
# Porcentaje mínimo de archivos que deben abrirse sin error fatal.
MIN_OPEN_PERCENT="${MIN_OPEN_PERCENT:-99}"

# nombre | repositorio | commit | rutas del sparse checkout (separadas por espacios)
SOURCES=(
  "pdfjs|https://github.com/mozilla/pdf.js|79cabe3657648676ceaeb76d3677fd1abff73e77|/test/pdfs/*.pdf /test/test_manifest.json"
  "py-pdf|https://github.com/py-pdf/sample-files|ef81aaf7595f8662f063375a9cd5cb6671ffb295|*.pdf"
)
PASSWORDS_MANIFEST="pdfjs/test/test_manifest.json"
# Contraseñas que no están en el manifiesto: test/unit/api_spec.js de pdf.js
# y el README de py-pdf/sample-files.
PASSWORDS=(
  "pr6531_1.pdf=asdfasdf"
  "print_protection.pdf=1234"
  "libreoffice-writer-password.pdf=openpassword"
)

fetch() {
  mkdir -p "$CORPUS_DIR"
  for source in "${SOURCES[@]}"; do
    IFS='|' read -r name url commit paths <<< "$source"
    local dir="$CORPUS_DIR/$name"
    local patterns
    read -ra patterns <<< "$paths"
    if [[ -d "$dir/.git" ]] && [[ "$(git -C "$dir" rev-parse HEAD)" == "$commit" ]] \
      && [[ "$(git -C "$dir" sparse-checkout list)" == "$(printf '%s\n' "${patterns[@]}")" ]] \
      && [[ "$(git -C "$dir" config core.autocrlf)" == false ]]; then
      echo "$name: ya está en $commit"
      continue
    fi
    echo "$name: descargando $url@$commit"
    rm -rf "$dir"
    git init -q "$dir"
    git -C "$dir" remote add origin "$url"
    # Los PDFs se comparan byte a byte: sin conversión de finales de línea
    # (con core.autocrlf=true, Git para Windows mete \r y rompe los offsets).
    git -C "$dir" config core.autocrlf false
    # En Git Bash (Windows), MSYS convertiría `/test/...` en una ruta de Windows.
    MSYS_NO_PATHCONV=1 git -C "$dir" sparse-checkout set --no-cone "${patterns[@]}"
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
  local args=(--min-open-percent "$MIN_OPEN_PERCENT")
  if [[ -f "$CORPUS_DIR/$PASSWORDS_MANIFEST" ]]; then
    args+=(--passwords "$CORPUS_DIR/$PASSWORDS_MANIFEST")
  fi
  for password in "${PASSWORDS[@]}"; do
    args+=(--password "$password")
  done
  cargo run --release --locked -p pdfu-document --example corpus -- "${args[@]}" "$CORPUS_DIR"
}

case "${1:-}" in
  fetch) fetch ;;
  run) run ;;
  *) sed -n '2,12p' "$0"; exit 2 ;;
esac
