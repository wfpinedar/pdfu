# ADR 0010: Renderizar con un adaptador de hayro

- **Estado:** aceptado
- **Fecha:** 2026-12-18

## Contexto

M3 necesita convertir páginas en píxeles con buena fidelidad: content
streams, fuentes (Type1, TrueType, CFF, Type3, CMaps), imágenes (JPEG,
JPEG 2000, JBIG2, CCITT), transparencia, sombreados y patrones. Un motor
propio sobre nuestro parser llevaría meses antes de igualar a un visor
corriente, y hasta entonces la GUI (M4) no podría enseñar nada.

[`hayro`](https://github.com/LaurenzV/hayro) es un renderizador de PDF en
Rust puro (Apache-2.0 o MIT) que cumple el [ADR 0001](0001-rust-puro.md):
sin PDFium ni otros motores en C. Trae su propio parser (`hayro-syntax`), un
intérprete (`hayro-interpret`) y rasteriza con `vello_cpu`.

## Decisión

El renderizador de M3 es **`HayroRenderer`**, un adaptador de hayro 0.10
detrás del puerto `PageRenderer` ([ADR 0004](0004-capas-y-puertos.md)). La
GUI y la CLI solo conocen el puerto: el motor se puede cambiar sin tocarlas.

Reglas del adaptador:

- **El modelo manda.** El tamaño del pixmap sale de `pdfu-document`
  (`Page::size`: CropBox recortado, rotación y `/UserUnit`, que hayro
  ignora) y el dibujo de hayro se escala para llenarlo. Así la GUI y el
  renderizador nunca discrepan sobre el tamaño de una página. Las páginas se
  emparejan por índice; si hayro ve menos páginas que pdfu, es un error.
- **Sin páginas en blanco engañosas.** hayro recorta el dibujo a
  CropBox ∩ MediaBox tal como vienen en el archivo. Si esa intersección es
  vacía (cajas nulas o disjuntas, que el modelo sí sustituye), devolvemos
  `RenderError::Engine` en lugar de una página blanca que oculta su
  contenido.
- **Pánicos capturados.** Cada lectura y cada página pasan por
  `catch_unwind`. Un pánico de hayro se convierte en `RenderError::Engine`:
  un PDF malicioso no tumba la aplicación.
- **Un análisis por documento.** Abrir un `Pdf` de hayro cuesta; el
  adaptador guarda el último, asociado a los bytes del documento
  (`Arc::ptr_eq` sobre `Document::shared_bytes`, sin copiarlos). `Pdf` es
  `Send + Sync`; la `RenderCache` de hayro no lo es (`Rc`/`RefCell`), así que
  se crea una en cada llamada.
- **La contraseña la decide pdfu.** hayro recibe la contraseña que aceptó
  `pdfu-syntax` (`File::password`), ya normalizada con SASLprep en R5/R6,
  porque hayro no aplica SASLprep. Si con ella hayro no descifra, se prueba
  la vacía.
- **Tamaños validados antes.** `hayro::render` convierte el tamaño a `u16`
  sin comprobarlo; el adaptador valida la escala y limita cada lado a
  `MAX_DIMENSION` (16 384 px) antes de llamar a hayro.
- **Regiones por desplazamiento.** Una región (tile) se dibuja con la misma
  transformación que la página entera más una traslación entera, en un
  pixmap del tamaño de la región: los tiles encajan sin costuras (como mucho
  1 nivel de diferencia por redondeo) y la página completa puede pasar de
  `MAX_DIMENSION` (hasta `MAX_PAGE_SIDE`, 2^20 px). La geometría
  (`page_pixel_size`, validación de regiones) es del crate, no del adaptador,
  para que la vista y cualquier motor redondeen igual.

## Alternativas consideradas

- **Motor propio** (intérprete sobre nuestro parser, `tiny-skia`, `skrifa`,
  `zune-jpeg`): control total y un solo parser, pero meses de trabajo hasta
  igualar a hayro, que ya pasa el 99,6 % de las páginas del corpus. Queda
  abierto: el puerto permite sustituir hayro si algún día hace falta.
- **PDFium, MuPDF o poppler** (C/C++): descartados por el
  [ADR 0001](0001-rust-puro.md).
- **Pasar a hayro los objetos de nuestro parser:** hayro no acepta un
  modelo externo, y bifurcarlo nos haría mantener un motor ajeno.

## Consecuencias

- **Parseo doble.** El archivo se analiza dos veces (pdfu y hayro), como ya
  preveía el [ADR 0002](0002-parser-propio.md). Si discrepan, gana el modelo
  de pdfu en el tamaño y en el número de páginas. En el corpus hay 5
  archivos rotos que pdfu abre y hayro no (`invalid PDF`), y 3 páginas con
  cajas inválidas que hayro no puede dibujar. Cuando haya escritura (M7) se
  podrá dar a hayro una copia reescrita por pdfu de esos archivos.
- **Cifrado solo de adjuntos.** Con `/EFF` y streams en claro, hayro exige
  igualmente la contraseña: esos documentos solo se dibujan con la
  contraseña del adjunto. En el corpus son 2 archivos
  (`auth-event-ef-open.pdf` y `encrypted-attachment.pdf`, que hayro da por
  inválido). Una prueba deja fijado este comportamiento.
- **Sin cancelación ni límites de coste.** hayro no permite interrumpir una
  página a medias ni acotar el tamaño de las imágenes que decodifica. Una
  página puede tardar segundos a cualquier escala: `issue16263.pdf` dibuja 15
  veces una máscara suave de 34 862 × 4332 px y tarda unos 4 s en release
  (más de 25 s con AddressSanitizer en el fuzzer). El visor de M4 debe dibujar
  fuera del hilo de la interfaz y descartar los resultados que ya no hagan
  falta, en lugar de esperar a que una página acabe.
- **Dependencias.** hayro añade 65 crates. Todos pasan `cargo-deny`
  (licencias Apache-2.0, MIT, BSD-3-Clause, Zlib y Unicode-3.0). El binario
  `pdfu` pasa a unos 10 MB.
- **Datos embebidos con aviso de licencia.** hayro incluye las 14 fuentes
  estándar de Foxit extraídas de PDFium (`hayro-font`, BSD-3, © 2014 PDFium
  Authors y Foxit Software), las CMaps de Adobe (`hayro-cmap`, BSD-3,
  © 1990-2023 Adobe) y perfiles ICC (`hayro-interpret`, CC0). Son datos, no
  el motor PDFium, así que el ADR 0001 se cumple. Pero las licencias BSD
  obligan a reproducir sus avisos al distribuir binarios: **M6 debe incluir
  un archivo de avisos de terceros** (THIRD-PARTY-NOTICES) en los paquetes.
- **Calidad medida.** `scripts/corpus.sh render` dibuja todo el corpus (en
  CI también) y exige el 99,5 % de las páginas, ninguna discrepancia de
  tamaño con el modelo y que la huella de cada página (luminancia 8 × 8 y
  color 2 × 2) coincida con la versionada en `tests/render-fingerprints.tsv`:
  así una actualización de hayro que cambie el dibujo se nota y se revisa. Las pruebas visuales de `pdfu-render` comparan
  páginas de un fixture con imágenes de referencia, con tolerancia. Resultados
  y comparación con poppler: [docs/rendimiento.md](../rendimiento.md).
- **Seguimiento de versiones.** hayro está en 0.x y cambia su API entre
  versiones menores. La actualización se hace a mano, con el corpus y las
  pruebas visuales como red.
