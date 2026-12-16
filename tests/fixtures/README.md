# Fixtures de prueba

PDFs pequeños, versionados en git y compartidos por todos los crates. Cada
archivo debe tener aquí su origen y su propósito. **No se editan a mano**: los
offsets de la xref dependen de cada byte (`.gitattributes` los marca como binarios).

| Archivo | Origen | Propósito |
|---|---|---|
| `minimal.pdf` | Generado por script (5 objetos, xref clásica, Helvetica) | PDF 1.7 válido más simple: 1 página tamaño Letter con texto |

Para colecciones grandes de PDFs reales (pdf.js, GovDocs, PDFs rotos) se
usará un corpus externo no versionado: ver hito M1 en `ROADMAP.md`.
