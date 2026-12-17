# ADR 0007: Descifrado en `pdfu-syntax` con primitivas de RustCrypto

- **Estado:** aceptado
- **Fecha:** 2026-12-17

## Contexto

El 2,3 % del corpus externo (27 de 1173 PDFs) está cifrado con el Standard
Security Handler (ISO 32000-2, §7.6.4), en todas sus variantes: RC4 de 40 a
128 bits (R2 y R3), AES-128 con filtros de cifrado con nombre (R4) y AES-256
(R5, obsoleto, y R6). La mayoría usa la contraseña de usuario vacía: se
pueden abrir sin preguntar nada. Sin descifrar, sus streams son ilegibles y,
si el árbol de páginas está en un object stream, no se ven ni las páginas.

El descifrado afecta a la carga de objetos: los strings de cada objeto
indirecto, los datos de cada stream y los object streams (que hay que
descifrar antes de poder leer los objetos que contienen). La clave de cada
objeto depende de su número y generación (R2 a R4).

El ADR 0001 permite crates Rust puros de terceros si pasan `cargo-deny`.

## Decisión

- **Dónde:** módulo `crypt` de `pdfu-syntax`. `File::parse_with_password`
  autentica al abrir (`File::parse` prueba la contraseña vacía) y la carga
  de objetos descifra strings y streams de forma transparente. Si falta la
  contraseña, el archivo se abre igualmente (para inspeccionarlo con
  `pdfu objects`) en estado `PasswordRequired`; `pdfu-document` se niega a
  abrir el documento con un error que la CLI y la GUI convierten en una
  petición de contraseña.
- **Primitivas:** `aes` (cifrado de bloque AES-128/256), `md-5` y `sha2`
  (MD5 y SHA-256/384/512), de RustCrypto: Rust puro, `MIT OR Apache-2.0`,
  auditadas y muy usadas. El modo CBC (unas líneas de XOR encadenado) es
  propio para tolerar datos truncados y relleno incorrecto, que en PDFs
  reales aparecen. `unicode-normalization` para el NFKC de SASLprep
  (contraseñas R5/R6 con caracteres no ASCII).
- **RC4, propio:** son unas 20 líneas y el crate `rc4` fija la longitud de
  la clave en el tipo, cuando en PDF va de 5 a 16 bytes según el archivo.
  Se valida con los vectores del RFC 6229.
- **Algoritmos de la norma** (claves de archivo y de objeto, contraseñas de
  usuario y propietario, hash 2.B de R6): propios, validados contra
  fixtures cifrados por una implementación independiente (`generate.py`:
  Python con `hashlib`, RC4 en Python y AES de OpenSSL) y contra los PDFs
  cifrados del corpus, cuyas contraseñas publica pdf.js.
- **Solo lectura:** cifrar al guardar queda para M11 (`pdfu-crypt`).

## Alternativas consideradas

- **Descifrar en `pdfu-document`** (como sugería la tabla de crates): la
  capa sintáctica tendría que exponer un puerto para descifrar en mitad de
  la carga de objetos y de object streams, y el catálogo se leería antes de
  poder descifrarlo. Más complejo y sin ventaja: es parte de leer objetos,
  igual que los filtros.
- **Implementar AES, MD5 y SHA-2:** sin sentido; son primitivas estándar
  con implementaciones Rust puras de referencia.
- **Crate `pdf`/`lopdf` para esta parte:** contradice el ADR 0002 (parser
  propio) y no aporta las tolerancias que necesitamos.

## Consecuencias

- ✅ Los PDFs cifrados con contraseña vacía se abren sin que el usuario note
  nada; los demás piden contraseña en la CLI (`--password`) y en la GUI.
- ✅ Las dependencias nuevas son pequeñas, permisivas y de un solo origen
  (RustCrypto), sin código C.
- ⚠️ La criptografía de PDF es débil por diseño (RC4, MD5): leerla es
  necesario; recomendarla al guardar no (M11 escribirá AES-256).
- ⚠️ Los permisos (`/P`) se exponen pero no se imponen en esta capa: la
  interfaz decidirá cómo respetarlos.
