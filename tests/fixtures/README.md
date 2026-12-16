# Fixtures de prueba

PDFs pequeños, versionados en git y compartidos por todos los crates. **No se
editan a mano**: los genera [`generate.py`](generate.py), que calcula los
offsets de la xref (`.gitattributes` marca los PDF como binarios).

```sh
python tests/fixtures/generate.py   # regenera todos; deben salir idénticos
```

| Archivo | Caso que ejercita |
|---|---|
| `minimal.pdf` | PDF 1.7 válido más simple: 1 página tamaño Letter con texto, xref clásica |
| `incremental.pdf` | Actualización incremental: segunda xref con `/Prev`; el objeto 4 cambia y se añade `/Info` |
| `indirect-length.pdf` | `/Length` del stream como referencia indirecta (`6 0 R`) |
| `wrong-length.pdf` | `/Length` incorrecto (9999): se recupera buscando `endstream` |
| `junk-before-header.pdf` | Basura antes de `%PDF-`; offsets relativos a la cabecera |

Para añadir un caso: amplía `generate.py`, regenera, documéntalo aquí y
úsalo en una prueba. Para colecciones grandes de PDFs reales (pdf.js,
GovDocs, PDFs rotos) se usará un corpus externo no versionado (hito M1).
