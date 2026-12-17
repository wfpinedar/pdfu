//! Metadatos del documento: el diccionario de información (§14.3.3) y el
//! flujo XMP del catálogo (§14.3.2).

use pdfu_syntax::{DecodeLimits, Dictionary, File, Object};

use crate::date::PdfDate;
use crate::text::decode_text_string;

/// Tamaño máximo del paquete XMP decodificado (los grandes llevan miniaturas).
const MAX_XMP_LEN: usize = 16 * 1024 * 1024;
/// Máximo de nodos XML de un paquete XMP: límite de memoria ante datos hostiles.
const MAX_XMP_NODES: u32 = 200_000;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const PDF: &str = "http://ns.adobe.com/pdf/1.3/";
const PDFAID: &str = "http://www.aiim.org/pdfa/ns/id/";

/// Metadatos de un documento.
///
/// Los accesores (`title`, `author`…) combinan las dos fuentes: el
/// diccionario de información y, para lo que falte en él, el XMP. Lo que
/// está en el diccionario coincide así con lo que muestra `pdfinfo`. Las
/// fuentes por separado están en [`Metadata::info`] y [`Metadata::xmp`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    info: DocumentInfo,
    xmp: Option<Xmp>,
    xmp_error: Option<String>,
    merged: DocumentInfo,
}

impl Metadata {
    /// Título.
    pub fn title(&self) -> Option<&str> {
        self.merged.title.as_deref()
    }

    /// Autor (en XMP, los autores separados por `; `).
    pub fn author(&self) -> Option<&str> {
        self.merged.author.as_deref()
    }

    /// Asunto (en XMP, `dc:description`).
    pub fn subject(&self) -> Option<&str> {
        self.merged.subject.as_deref()
    }

    /// Palabras clave.
    pub fn keywords(&self) -> Option<&str> {
        self.merged.keywords.as_deref()
    }

    /// Aplicación que creó el documento original (en XMP, `xmp:CreatorTool`).
    pub fn creator(&self) -> Option<&str> {
        self.merged.creator.as_deref()
    }

    /// Aplicación que lo convirtió a PDF.
    pub fn producer(&self) -> Option<&str> {
        self.merged.producer.as_deref()
    }

    /// Fecha de creación.
    pub fn creation_date(&self) -> Option<PdfDate> {
        self.merged.creation_date
    }

    /// Fecha de la última modificación.
    pub fn modification_date(&self) -> Option<PdfDate> {
        self.merged.modification_date
    }

    /// Diccionario de información tal como está en el archivo.
    pub fn info(&self) -> &DocumentInfo {
        &self.info
    }

    /// Metadatos XMP, si el catálogo los tiene y se pudieron leer.
    pub fn xmp(&self) -> Option<&Xmp> {
        self.xmp.as_ref()
    }

    /// Por qué no se pudo leer el flujo XMP del catálogo, si lo había.
    pub fn xmp_error(&self) -> Option<&str> {
        self.xmp_error.as_deref()
    }
}

/// Diccionario de información (`/Info` del trailer, §14.3.3), con los
/// strings ya decodificados. Los valores vacíos o ilegibles se omiten.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocumentInfo {
    /// `/Title`.
    pub title: Option<String>,
    /// `/Author`.
    pub author: Option<String>,
    /// `/Subject`.
    pub subject: Option<String>,
    /// `/Keywords`.
    pub keywords: Option<String>,
    /// `/Creator`: aplicación que creó el documento original.
    pub creator: Option<String>,
    /// `/Producer`: aplicación que lo convirtió a PDF.
    pub producer: Option<String>,
    /// `/CreationDate`.
    pub creation_date: Option<PdfDate>,
    /// `/ModDate`.
    pub modification_date: Option<PdfDate>,
    /// `/Trapped`: `True`, `False` o `Unknown`.
    pub trapped: Option<String>,
    /// Entradas no estándar con texto, en el orden del archivo.
    pub custom: Vec<(String, String)>,
    /// Fechas que no se pudieron leer: clave y texto original.
    pub invalid_dates: Vec<(String, String)>,
}

/// Propiedades básicas de un paquete XMP (§14.3.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Xmp {
    /// `dc:title` (en el idioma por defecto si hay varios).
    pub title: Option<String>,
    /// `dc:creator`: autores, en orden.
    pub creators: Vec<String>,
    /// `dc:description`.
    pub description: Option<String>,
    /// `pdf:Keywords` o, si falta, `dc:subject` separado por comas.
    pub keywords: Option<String>,
    /// `pdf:Producer`.
    pub producer: Option<String>,
    /// `xmp:CreatorTool`.
    pub creator_tool: Option<String>,
    /// `xmp:CreateDate`.
    pub create_date: Option<PdfDate>,
    /// `xmp:ModifyDate`.
    pub modify_date: Option<PdfDate>,
    /// `xmp:MetadataDate`.
    pub metadata_date: Option<PdfDate>,
    /// Conformidad PDF/A declarada (`pdfaid:part` y `pdfaid:conformance`),
    /// p. ej. `PDF/A-2b`.
    pub pdfa: Option<String>,
    packet: String,
}

impl Xmp {
    /// Lee un paquete XMP (UTF-8 o UTF-16 con BOM).
    ///
    /// # Errors
    ///
    /// [`XmpError`] si no es XML bien formado.
    ///
    /// # Examples
    ///
    /// ```
    /// let xmp = pdfu_document::Xmp::parse(br#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
    ///   <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    ///     <rdf:Description xmlns:pdf="http://ns.adobe.com/pdf/1.3/" pdf:Producer="pdfu"/>
    ///   </rdf:RDF></x:xmpmeta>"#)?;
    /// assert_eq!(xmp.producer.as_deref(), Some("pdfu"));
    /// # Ok::<(), pdfu_document::XmpError>(())
    /// ```
    pub fn parse(bytes: &[u8]) -> Result<Self, XmpError> {
        let text = decode_xml_text(bytes);
        // Algunos productores dejan basura antes del paquete y relleno al final.
        let start = text.find('<').unwrap_or(text.len());
        let packet = text[start..]
            .trim_end_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_owned();
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_XMP_NODES,
            ..roxmltree::ParsingOptions::default()
        };
        let doc = roxmltree::Document::parse_with_options(&packet, options)
            .map_err(|error| XmpError(error.to_string()))?;
        let properties = Properties { doc: &doc };

        let keywords = properties.text(PDF, "Keywords").or_else(|| {
            let subjects = properties.list(DC, "subject");
            (!subjects.is_empty()).then(|| subjects.join(", "))
        });
        let pdfa = properties.text(PDFAID, "part").map(|part| {
            let conformance = properties
                .text(PDFAID, "conformance")
                .unwrap_or_default()
                .to_lowercase();
            format!("PDF/A-{part}{conformance}")
        });
        let xmp = Self {
            title: properties.text(DC, "title"),
            creators: properties.list(DC, "creator"),
            description: properties.text(DC, "description"),
            keywords,
            producer: properties.text(PDF, "Producer"),
            creator_tool: properties.text(XMP, "CreatorTool"),
            create_date: properties.date(XMP, "CreateDate"),
            modify_date: properties.date(XMP, "ModifyDate"),
            metadata_date: properties.date(XMP, "MetadataDate"),
            pdfa,
            packet: String::new(),
        };
        Ok(Self { packet, ..xmp })
    }

    /// Paquete XMP completo, como texto.
    pub fn packet(&self) -> &str {
        &self.packet
    }
}

/// Paquete XMP que no es XML bien formado.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid XMP: {0}")]
pub struct XmpError(String);

/// Lee los metadatos del documento.
pub(crate) fn read(file: &File, catalog: &Dictionary) -> Metadata {
    let info = file
        .trailer()
        .get(b"Info")
        .and_then(|info| file.resolve(info).ok())
        .and_then(|info| info.as_dict().cloned())
        .map(|dict| read_info(file, &dict))
        .unwrap_or_default();

    let (xmp, xmp_error) = match read_xmp(file, catalog) {
        Ok(xmp) => (xmp, None),
        Err(error) => {
            tracing::warn!(%error, "unreadable XMP metadata");
            (None, Some(error))
        }
    };

    let merged = merge(&info, xmp.as_ref());
    Metadata {
        info,
        xmp,
        xmp_error,
        merged,
    }
}

fn read_info(file: &File, dict: &Dictionary) -> DocumentInfo {
    let mut info = DocumentInfo::default();
    for (key, value) in dict.iter() {
        let Ok(value) = file.resolve(value) else {
            continue;
        };
        let key = key.as_bytes();
        if key == b"Trapped" {
            info.trapped = match &*value {
                Object::Name(name) => Some(String::from_utf8_lossy(name.as_bytes()).into_owned()),
                Object::Boolean(true) => Some("True".to_owned()),
                Object::Boolean(false) => Some("False".to_owned()),
                _ => None,
            };
            continue;
        }
        let Some(text) = value
            .as_string()
            .map(|string| decode_text_string(string.as_bytes()))
            .filter(|text| !text.trim().is_empty())
        else {
            continue;
        };
        let slot = match key {
            b"Title" => &mut info.title,
            b"Author" => &mut info.author,
            b"Subject" => &mut info.subject,
            b"Keywords" => &mut info.keywords,
            b"Creator" => &mut info.creator,
            b"Producer" => &mut info.producer,
            b"CreationDate" | b"ModDate" => {
                let date = PdfDate::parse_pdf(&text);
                if date.is_none() {
                    let key = String::from_utf8_lossy(key).into_owned();
                    info.invalid_dates.push((key, text));
                } else if key == b"CreationDate" {
                    info.creation_date = date;
                } else {
                    info.modification_date = date;
                }
                continue;
            }
            _ => {
                let key = String::from_utf8_lossy(key).into_owned();
                info.custom.push((key, text));
                continue;
            }
        };
        *slot = Some(text);
    }
    info
}

/// `Ok(None)` si el catálogo no tiene `/Metadata`; `Err` con el motivo si lo
/// tiene pero no se puede leer.
fn read_xmp(file: &File, catalog: &Dictionary) -> Result<Option<Xmp>, String> {
    let Some(entry) = catalog.get(b"Metadata") else {
        return Ok(None);
    };
    let object = file.resolve(entry).map_err(|error| error.to_string())?;
    let stream = match &*object {
        Object::Stream(stream) => stream,
        Object::Null => return Ok(None),
        _ => return Err("/Metadata is not a stream".to_owned()),
    };
    let decoded = file
        .decode_stream_with(stream, DecodeLimits::new(MAX_XMP_LEN))
        .map_err(|error| error.to_string())?;
    if !decoded.is_complete() {
        return Err("/Metadata uses an unsupported filter".to_owned());
    }
    Xmp::parse(&decoded.data)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// Lo del diccionario de información y, si falta, lo del XMP.
fn merge(info: &DocumentInfo, xmp: Option<&Xmp>) -> DocumentInfo {
    let Some(xmp) = xmp else {
        return info.clone();
    };
    let pick =
        |own: &Option<String>, fallback: &Option<String>| own.clone().or_else(|| fallback.clone());
    let authors = (!xmp.creators.is_empty()).then(|| xmp.creators.join("; "));
    DocumentInfo {
        title: pick(&info.title, &xmp.title),
        author: pick(&info.author, &authors),
        subject: pick(&info.subject, &xmp.description),
        keywords: pick(&info.keywords, &xmp.keywords),
        creator: pick(&info.creator, &xmp.creator_tool),
        producer: pick(&info.producer, &xmp.producer),
        creation_date: info.creation_date.or(xmp.create_date),
        modification_date: info.modification_date.or(xmp.modify_date),
        ..info.clone()
    }
}

/// Texto de un paquete XMP: UTF-16 si lleva BOM; si no, UTF-8.
fn decode_xml_text(bytes: &[u8]) -> String {
    if bytes.starts_with(b"\xFE\xFF") || bytes.starts_with(b"\xFF\xFE") {
        return decode_text_string(bytes);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

/// Valor de una propiedad XMP: texto simple o elementos de un contenedor
/// RDF (`rdf:Alt`, `rdf:Seq` o `rdf:Bag`), con su idioma.
enum Value {
    Text(String),
    Items(Vec<(Option<String>, String)>),
}

/// Búsqueda de propiedades en los `rdf:Description` de un paquete.
struct Properties<'d, 'input> {
    doc: &'d roxmltree::Document<'input>,
}

impl Properties<'_, '_> {
    /// Primera aparición de la propiedad, como atributo de `rdf:Description`
    /// (forma abreviada) o como elemento hijo.
    fn value(&self, namespace: &str, name: &str) -> Option<Value> {
        self.doc
            .descendants()
            .filter(|node| node.has_tag_name((RDF, "Description")))
            .find_map(|description| {
                if let Some(value) = description.attribute((namespace, name)) {
                    return Some(Value::Text(value.trim().to_owned()));
                }
                description
                    .children()
                    .find(|child| child.has_tag_name((namespace, name)))
                    .map(element_value)
            })
    }

    /// Texto de la propiedad: en un `rdf:Alt`, el de `x-default` o el primero.
    fn text(&self, namespace: &str, name: &str) -> Option<String> {
        let text = match self.value(namespace, name)? {
            Value::Text(text) => text,
            Value::Items(items) => {
                let default = items
                    .iter()
                    .position(|(lang, _)| lang.as_deref() == Some("x-default"))
                    .unwrap_or(0);
                items.into_iter().nth(default)?.1
            }
        };
        (!text.is_empty()).then_some(text)
    }

    /// Elementos de la propiedad (uno si es texto simple), sin los vacíos.
    fn list(&self, namespace: &str, name: &str) -> Vec<String> {
        let items = match self.value(namespace, name) {
            None => Vec::new(),
            Some(Value::Text(text)) => vec![text],
            Some(Value::Items(items)) => items.into_iter().map(|(_, text)| text).collect(),
        };
        items.into_iter().filter(|text| !text.is_empty()).collect()
    }

    fn date(&self, namespace: &str, name: &str) -> Option<PdfDate> {
        PdfDate::parse_iso8601(&self.text(namespace, name)?)
    }
}

fn element_value(element: roxmltree::Node<'_, '_>) -> Value {
    let container = element.children().find(|child| {
        child.has_tag_name((RDF, "Alt"))
            || child.has_tag_name((RDF, "Seq"))
            || child.has_tag_name((RDF, "Bag"))
    });
    match container {
        Some(container) => Value::Items(
            container
                .children()
                .filter(|child| child.has_tag_name((RDF, "li")))
                .map(|item| {
                    let lang = item.attribute((XML, "lang")).map(str::to_owned);
                    (lang, text_content(item))
                })
                .collect(),
        ),
        None => Value::Text(text_content(element)),
    }
}

/// Texto de un elemento y sus descendientes, sin espacios en los extremos.
fn text_content(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(roxmltree::Node::is_text)
        .filter_map(|text| text.text())
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
   <dc:title><rdf:Alt>
     <rdf:li xml:lang="es">Título</rdf:li>
     <rdf:li xml:lang="x-default">Title</rdf:li>
   </rdf:Alt></dc:title>
   <dc:creator><rdf:Seq><rdf:li>Ana</rdf:li><rdf:li>Luis</rdf:li></rdf:Seq></dc:creator>
   <dc:description><rdf:Alt><rdf:li xml:lang="es">Resumen</rdf:li></rdf:Alt></dc:description>
   <dc:subject><rdf:Bag><rdf:li>pdf</rdf:li><rdf:li>rust</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
      xmlns:pdf="http://ns.adobe.com/pdf/1.3/" pdf:Producer="pdfu fixtures"
      xmp:CreateDate="2026-12-17T10:30:00-05:00">
   <xmp:CreatorTool>  Editor  </xmp:CreatorTool>
   <xmp:ModifyDate>2026-12-18</xmp:ModifyDate>
   <xmp:MetadataDate>no es una fecha</xmp:MetadataDate>
  </rdf:Description>
  <rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">
   <pdfaid:part>2</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

    #[test]
    fn reads_element_attribute_and_container_forms() {
        let xmp = Xmp::parse(FULL.as_bytes()).unwrap();
        assert_eq!(xmp.title.as_deref(), Some("Title"));
        assert_eq!(xmp.creators, ["Ana", "Luis"]);
        assert_eq!(xmp.description.as_deref(), Some("Resumen"));
        assert_eq!(xmp.keywords.as_deref(), Some("pdf, rust"));
        assert_eq!(xmp.producer.as_deref(), Some("pdfu fixtures"));
        assert_eq!(xmp.creator_tool.as_deref(), Some("Editor"));
        assert_eq!(
            xmp.create_date.map(|d| d.to_string()).as_deref(),
            Some("2026-12-17T10:30:00-05:00")
        );
        assert_eq!(
            xmp.modify_date.map(|d| d.to_string()).as_deref(),
            Some("2026-12-18T00:00:00")
        );
        assert_eq!(xmp.metadata_date, None);
        assert_eq!(xmp.pdfa.as_deref(), Some("PDF/A-2b"));
        assert!(xmp.packet().starts_with("<?xpacket begin"));
    }

    #[test]
    fn tolerates_encodings_junk_and_padding() {
        let mut bytes = b"\xEF\xBB\xBFbasura".to_vec();
        bytes.extend_from_slice(FULL.as_bytes());
        bytes.extend_from_slice(b"\n   \0\0");
        let xmp = Xmp::parse(&bytes).unwrap();
        assert_eq!(xmp.creators, ["Ana", "Luis"]);

        let utf16: Vec<u8> = b"\xFE\xFF"
            .iter()
            .copied()
            .chain(FULL.encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(Xmp::parse(&utf16).unwrap().title.as_deref(), Some("Title"));
    }

    #[test]
    fn invalid_xml_is_an_error() {
        let error = Xmp::parse(b"<x:xmpmeta><rdf:RDF>").unwrap_err();
        assert!(error.to_string().starts_with("invalid XMP: "), "{error}");
        assert!(Xmp::parse(b"").is_err());
    }

    #[test]
    fn empty_packets_have_no_properties() {
        let xmp = Xmp::parse(br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"/>"#).unwrap();
        assert_eq!(xmp.title, None);
        assert_eq!(xmp.creators, Vec::<String>::new());
        assert_eq!(xmp.pdfa, None);
    }

    #[test]
    fn info_wins_and_xmp_fills_the_gaps() {
        let info = DocumentInfo {
            title: Some("Del Info".to_owned()),
            ..DocumentInfo::default()
        };
        let xmp = Xmp::parse(FULL.as_bytes()).unwrap();
        let merged = merge(&info, Some(&xmp));
        assert_eq!(merged.title.as_deref(), Some("Del Info"));
        assert_eq!(merged.author.as_deref(), Some("Ana; Luis"));
        assert_eq!(merged.subject.as_deref(), Some("Resumen"));
        assert_eq!(merged.creator.as_deref(), Some("Editor"));
        assert!(merged.creation_date.is_some());
        assert_eq!(merge(&info, None), info);
    }
}
