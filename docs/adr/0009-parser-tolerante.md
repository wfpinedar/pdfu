# ADR 0009: Parser de objetos tolerante, como pdf.js y poppler

- **Estado:** aceptado
- **Fecha:** 2026-12-17

## Contexto

Hasta M2 el parser de objetos era estricto dentro de diccionarios y arrays:
cualquier token que no formara un valor hacía fallar el objeto entero
(`UnexpectedToken`). En el corpus de regresión eso dejaba objetos ilegibles
y 3 archivos sin abrir por defectos que los lectores habituales pasan por
alto:

- nombres con espacios sin escapar (`/Arial,Unicode MS` deja `MS` suelto);
- `)` o `>` sueltos dentro de un diccionario;
- referencias sin generación (`26  R`);
- números pegados a símbolos (`297.6;`) y dígitos hexadecimales inválidos;
- objetos vacíos (`1 0 obj endobj`) y diccionarios sin `>>` final.

pdf.js (`Parser.getObj`) y poppler (`Parser::getObj`) saltan los tokens que
no forman un valor y siguen. Para un visor, abrir el documento con un valor
de menos es mejor que no abrirlo.

## Decisión

Dentro de un contenedor (diccionario o array), el parser:

- **salta** los bytes que no inician ningún token (`)`, `>`), los números
  mal formados y las palabras clave que no son valores (`MS`, una `R`
  suelta). Una `R` solo forma referencia con dos enteros no negativos
  delante;
- **descarta** las claves que no son nombres (y su valor, si es un
  contenedor) y las claves sin un valor válido;
- **cierra** lo que quede abierto al encontrar un `>>` dentro de un array o
  una palabra clave estructural (`obj`, `endobj`, `stream`, `endstream`,
  `xref`, `trailer`, `startxref`), que no se consume: quien llama la ve.
  Así un diccionario sin `>>` seguido de `stream` sigue siendo un stream.

En el lexer, los números terminan donde acaban sus cifras y los dígitos
hexadecimales inválidos se ignoran, como en pdf.js. Un objeto indirecto
vacío es `null` (§7.3.9).

**Sigue siendo un error:** el fin de los datos dentro de un objeto, un
string sin cerrar, un token inválido fuera de un contenedor y el límite de
anidamiento. Lo que se salta se registra con `tracing::debug!` y su offset.

**Invariante:** cada salto consume al menos un byte, y las palabras clave
estructurales detienen el contenedor sin consumirse, así que el parser
siempre termina. Dentro de un object stream no hay palabras clave
estructurales: cada objeto se lee solo hasta el offset del siguiente (como
en poppler), para que un array sin cerrar no recorra el resto del stream
una vez por objeto. Lo comprueban las pruebas de propiedades
(`parser_survives_pdf_like_noise`) y los fuzz targets `parse_object`,
`parse_file` y `open_document`.

## Alternativas consideradas

- **Seguir estrictos y reparar en la recuperación de la xref:** la
  recuperación busca objetos, no arregla su contenido; un diccionario con un
  `)` suelto seguiría sin leerse.
- **Modo estricto opcional:** útil para validar PDFs, pero no lo necesita
  ningún hito actual. Si llega (p. ej. un comando `pdfu check`), se puede
  añadir sin cambiar el modo por defecto.

## Consecuencias

- En el corpus se abre el 99,91 % (antes 99,74 %): 2 de los 3 fatales,
  más objetos legibles en archivos dañados y una página más en `issue22011`.
- Un PDF malformado puede leerse con algún valor de menos sin error
  visible; el registro de depuración lo explica. Como pdf.js, se prefiere
  mostrar el documento.
- `SyntaxErrorKind::InvalidHexString` desaparece de la API.
