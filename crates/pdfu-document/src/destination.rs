//! Destinos (§12.3.2) y acciones de navegación (§12.6.4): a qué página y
//! con qué vista lleva un marcador o, más adelante, un enlace.

use std::collections::{BTreeMap, HashMap};

use pdfu_syntax::{Dictionary, File, Object, ObjectId};

use crate::geometry::Rect;
use crate::name_tree;
use crate::text::decode_text_string;

/// Una página del documento y cómo mostrarla.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Destination {
    /// Índice de la página (desde 0).
    pub page: usize,
    /// Encuadre.
    pub view: View,
}

/// Encuadre de la página de destino (tabla 149). Las coordenadas están en el
/// espacio de usuario de la página; `None` significa «la actual».
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum View {
    /// `/XYZ`: esquina superior izquierda en (`left`, `top`) con `zoom`
    /// (1 = 100 %).
    Xyz {
        /// Coordenada x del borde izquierdo de la ventana.
        left: Option<f64>,
        /// Coordenada y del borde superior de la ventana.
        top: Option<f64>,
        /// Factor de ampliación.
        zoom: Option<f64>,
    },
    /// `/Fit`: la página entera. También es la vista de los destinos sin
    /// encuadre o con uno desconocido.
    Fit,
    /// `/FitH`: el ancho de la página, con `top` arriba.
    FitH {
        /// Coordenada y del borde superior de la ventana.
        top: Option<f64>,
    },
    /// `/FitV`: el alto de la página, con `left` a la izquierda.
    FitV {
        /// Coordenada x del borde izquierdo de la ventana.
        left: Option<f64>,
    },
    /// `/FitR`: el rectángulo dado.
    FitR(Rect),
    /// `/FitB`: el contenido de la página (su caja de contorno).
    FitB,
    /// `/FitBH`: el ancho del contenido, con `top` arriba.
    FitBH {
        /// Coordenada y del borde superior de la ventana.
        top: Option<f64>,
    },
    /// `/FitBV`: el alto del contenido, con `left` a la izquierda.
    FitBV {
        /// Coordenada x del borde izquierdo de la ventana.
        left: Option<f64>,
    },
}

/// Adónde lleva un marcador o un enlace.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Target {
    /// Una página de este documento (los destinos con nombre ya resueltos).
    Destination(Destination),
    /// Un destino que no lleva a ninguna página: nombre sin definir, página
    /// que no está en el documento o sintaxis inválida.
    BrokenDestination,
    /// `/URI`: una dirección web.
    Uri(String),
    /// `/GoToR`: un destino en otro PDF.
    RemoteFile {
        /// Ruta del archivo, si se indica.
        file: Option<String>,
        /// Destino en ese archivo, si es legible.
        destination: Option<RemoteDestination>,
        /// `/NewWindow`: abrirlo en otra ventana (`None`: lo decide el
        /// visor).
        new_window: Option<bool>,
    },
    /// `/Launch`: abrir un archivo o ejecutar una aplicación.
    Launch {
        /// Archivo, si se indica.
        file: Option<String>,
    },
    /// `/Named`: una acción del visor, como `NextPage` o `Print`.
    Named(String),
    /// `/JavaScript`: no se ejecuta.
    JavaScript,
    /// Otra acción (`/SubmitForm`, `/Sound`…), con su tipo.
    Unsupported(String),
}

/// Destino en otro documento.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteDestination {
    /// Página (desde 0) y encuadre.
    Page {
        /// Índice de la página.
        page: usize,
        /// Encuadre.
        view: View,
    },
    /// Destino con nombre de ese documento.
    Named(String),
}

/// Destinos con nombre del documento (§12.3.2.4): los del árbol
/// `/Names /Dests` y los del diccionario `/Dests` de PDF 1.1.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NamedDestinations {
    entries: BTreeMap<Vec<u8>, Destination>,
    invalid: usize,
}

impl NamedDestinations {
    /// Destino con el nombre `name` (bytes del string o del nombre PDF).
    pub fn get(&self, name: &[u8]) -> Option<&Destination> {
        self.entries.get(name)
    }

    /// Número de destinos válidos.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// No hay ningún destino válido.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Destinos ordenados por nombre. El nombre son bytes: para mostrarlo,
    /// [`decode_text_string`](crate::decode_text_string).
    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &Destination)> {
        self.entries
            .iter()
            .map(|(name, destination)| (name.as_slice(), destination))
    }

    /// Destinos con nombre que no llevan a ninguna página del documento.
    pub fn invalid_count(&self) -> usize {
        self.invalid
    }
}

/// Lo necesario para convertir destinos en páginas.
pub(crate) struct Resolver<'d> {
    pub(crate) file: &'d File,
    pub(crate) page_index: &'d HashMap<ObjectId, usize>,
    pub(crate) page_count: usize,
    /// Destinos con nombre; `None` mientras se leen ellos mismos (un
    /// destino con nombre no puede remitir a otro).
    pub(crate) named: Option<&'d NamedDestinations>,
}

impl Resolver<'_> {
    /// Destino local escrito como array, diccionario con `/D` o nombre.
    pub(crate) fn destination(&self, object: &Object) -> Option<Destination> {
        let object = self.file.resolve(object).ok()?;
        match &*object {
            Object::Array(array) => self.explicit(array),
            Object::Dictionary(dict) => {
                // `/D` de un destino con nombre (§12.3.2.4): solo un nivel.
                let inner = self.file.resolve(dict.get(b"D")?).ok()?;
                self.explicit(inner.as_array()?)
            }
            Object::String(name) => self.named?.get(name.as_bytes()).copied(),
            Object::Name(name) => self.named?.get(name.as_bytes()).copied(),
            _ => None,
        }
    }

    /// `[página encuadre parámetros…]`. La página es una referencia a una
    /// página de este documento o, tolerando a algunos escritores, su índice.
    fn explicit(&self, array: &[Object]) -> Option<Destination> {
        let page = match array.first()? {
            Object::Reference(id) => self.page_index.get(id).copied(),
            Object::Integer(index) => usize::try_from(*index)
                .ok()
                .filter(|&index| index < self.page_count),
            _ => None,
        }?;
        Some(Destination {
            page,
            view: view(self.file, &array[1..]),
        })
    }

    /// Adónde lleva un elemento con `/A` (acción) o `/Dest` (destino). Si
    /// están los dos, como pdf.js, gana la acción.
    pub(crate) fn target(&self, dict: &Dictionary) -> Option<Target> {
        let action = dict
            .get(b"A")
            .and_then(|action| self.file.resolve(action).ok())
            .and_then(|action| action.as_dict().map(|action| self.action(action)));
        action.or_else(|| {
            let destination = dict.get(b"Dest")?;
            Some(
                self.destination(destination)
                    .map_or(Target::BrokenDestination, Target::Destination),
            )
        })
    }

    fn action(&self, action: &Dictionary) -> Target {
        let kind = name_text(self.file, action.get(b"S")).unwrap_or_default();
        match kind.as_str() {
            "GoTo" => action
                .get(b"D")
                .and_then(|destination| self.destination(destination))
                .map_or(Target::BrokenDestination, Target::Destination),
            "GoToR" => Target::RemoteFile {
                file: file_spec(self.file, action.get(b"F")),
                destination: action
                    .get(b"D")
                    .and_then(|destination| remote_destination(self.file, destination)),
                new_window: action
                    .get(b"NewWindow")
                    .and_then(|value| self.file.resolve(value).ok()?.as_bool()),
            },
            "URI" => match text(self.file, action.get(b"URI")) {
                Some(uri) => Target::Uri(uri),
                None => Target::Unsupported(kind),
            },
            "Launch" => Target::Launch {
                file: file_spec(self.file, action.get(b"F")).or_else(|| {
                    // `/Win << /F … >>` (Windows), en desuso.
                    let windows = self.file.resolve(action.get(b"Win")?).ok()?;
                    file_spec(self.file, windows.as_dict()?.get(b"F"))
                }),
            },
            "Named" => Target::Named(name_text(self.file, action.get(b"N")).unwrap_or_default()),
            "JavaScript" => Target::JavaScript,
            _ => Target::Unsupported(kind),
        }
    }
}

/// Lee los destinos con nombre del catálogo.
pub(crate) fn read_named(
    file: &File,
    catalog: &Dictionary,
    page_index: &HashMap<ObjectId, usize>,
    page_count: usize,
) -> NamedDestinations {
    let resolver = Resolver {
        file,
        page_index,
        page_count,
        named: None,
    };
    let mut named = NamedDestinations::default();

    let tree = catalog
        .get(b"Names")
        .and_then(|names| file.resolve(names).ok())
        .and_then(|names| names.as_dict()?.get(b"Dests").cloned());
    let mut entries = tree.map_or_else(Vec::new, |root| name_tree::entries(file, &root));
    // El diccionario de PDF 1.1, para los nombres que no estén en el árbol.
    if let Some(dests) = catalog
        .get(b"Dests")
        .and_then(|dests| file.resolve(dests).ok())
        && let Some(dests) = dests.as_dict()
    {
        entries.extend(
            dests
                .iter()
                .map(|(name, value)| (name.as_bytes().to_vec(), value.clone())),
        );
    }

    for (name, value) in entries {
        if named.entries.contains_key(&name) {
            continue;
        }
        match resolver.destination(&value) {
            Some(destination) => {
                named.entries.insert(name, destination);
            }
            None => named.invalid += 1,
        }
    }
    named
}

/// Destino de `/GoToR`: la página es un índice en el otro archivo.
fn remote_destination(file: &File, object: &Object) -> Option<RemoteDestination> {
    let object = file.resolve(object).ok()?;
    match &*object {
        Object::Array(array) => {
            let page = file.resolve(array.first()?).ok()?.as_integer()?;
            Some(RemoteDestination::Page {
                page: usize::try_from(page).ok()?,
                view: view(file, &array[1..]),
            })
        }
        Object::String(name) => Some(RemoteDestination::Named(decode_text_string(
            name.as_bytes(),
        ))),
        Object::Name(name) => Some(RemoteDestination::Named(
            String::from_utf8_lossy(name.as_bytes()).into_owned(),
        )),
        _ => None,
    }
}

/// Encuadre: `[/Nombre parámetros…]`. Sin nombre o con uno desconocido,
/// la página entera.
fn view(file: &File, rest: &[Object]) -> View {
    let coordinate = |index: usize| -> Option<f64> {
        let value = file.resolve(rest.get(index)?).ok()?.as_number()?;
        value.is_finite().then_some(value)
    };
    let Some(kind) = rest.first().and_then(|kind| name_text(file, Some(kind))) else {
        return View::Fit;
    };
    match kind.as_str() {
        "XYZ" => View::Xyz {
            left: coordinate(1),
            top: coordinate(2),
            // 0 equivale a null: conservar el zoom actual (§12.3.2.2).
            zoom: coordinate(3).filter(|&zoom| zoom > 0.0),
        },
        "FitH" => View::FitH { top: coordinate(1) },
        "FitV" => View::FitV {
            left: coordinate(1),
        },
        "FitR" => {
            let numbers: Option<Vec<f64>> = (1..=4).map(coordinate).collect();
            numbers
                .and_then(|numbers| Rect::from_numbers(&numbers))
                .map_or(View::Fit, View::FitR)
        }
        "FitB" => View::FitB,
        "FitBH" => View::FitBH { top: coordinate(1) },
        "FitBV" => View::FitBV {
            left: coordinate(1),
        },
        _ => View::Fit,
    }
}

/// Ruta de una especificación de archivo (§7.11): un string o un
/// diccionario con `/UF` (texto Unicode) o, si no, `/F`, `/Unix`, `/DOS` o
/// `/Mac`.
fn file_spec(file: &File, value: Option<&Object>) -> Option<String> {
    let value = file.resolve(value?).ok()?;
    match &*value {
        Object::String(path) => Some(decode_text_string(path.as_bytes())),
        Object::Dictionary(spec) => [&b"UF"[..], b"F", b"Unix", b"DOS", b"Mac"]
            .into_iter()
            .find_map(|key| text(file, spec.get(key))),
        _ => None,
    }
}

/// String de texto no vacío. Las URI deberían ser ASCII; si no, se prueba
/// UTF-8 y, por último, las reglas de los strings de texto.
fn text(file: &File, value: Option<&Object>) -> Option<String> {
    let value = file.resolve(value?).ok()?;
    let bytes = value.as_string()?.as_bytes();
    let text = match std::str::from_utf8(bytes) {
        Ok(text) if !bytes.starts_with(b"\xFE\xFF") => text.trim_end_matches('\0').to_owned(),
        _ => decode_text_string(bytes),
    };
    (!text.is_empty()).then_some(text)
}

/// Nombre PDF (resuelto) como texto.
fn name_text(file: &File, value: Option<&Object>) -> Option<String> {
    let value = file.resolve(value?).ok()?;
    let name = value.as_name()?;
    Some(String::from_utf8_lossy(name.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfu_syntax::{Name, PdfString};

    fn file() -> File {
        File::parse(
            b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n"
                .to_vec(),
        )
        .unwrap()
    }

    fn name(text: &str) -> Object {
        Object::Name(Name::from(text))
    }

    fn page_ref(number: u32) -> Object {
        Object::Reference(ObjectId::new(number, 0))
    }

    fn with_resolver<T>(
        named: Option<&NamedDestinations>,
        f: impl FnOnce(&Resolver<'_>) -> T,
    ) -> T {
        let file = file();
        let page_index = HashMap::from([(ObjectId::new(10, 0), 0), (ObjectId::new(11, 0), 1)]);
        f(&Resolver {
            file: &file,
            page_index: &page_index,
            page_count: 2,
            named,
        })
    }

    fn explicit(items: Vec<Object>) -> Option<Destination> {
        with_resolver(None, |resolver| resolver.destination(&Object::Array(items)))
    }

    #[test]
    fn every_view() {
        let destination = explicit(vec![
            page_ref(11),
            name("XYZ"),
            Object::Integer(72),
            Object::Null,
            Object::Real(1.5),
        ])
        .unwrap();
        assert_eq!(destination.page, 1);
        assert_eq!(
            destination.view,
            View::Xyz {
                left: Some(72.0),
                top: None,
                zoom: Some(1.5)
            }
        );
        let view = |items: Vec<Object>| {
            let mut array = vec![page_ref(10)];
            array.extend(items);
            explicit(array).unwrap().view
        };
        assert_eq!(view(vec![name("Fit")]), View::Fit);
        assert_eq!(
            view(vec![name("FitH"), Object::Integer(700)]),
            View::FitH { top: Some(700.0) }
        );
        assert_eq!(
            view(vec![name("FitV"), Object::Null]),
            View::FitV { left: None }
        );
        assert_eq!(
            view(vec![
                name("FitR"),
                Object::Integer(10),
                Object::Integer(20),
                Object::Integer(5),
                Object::Integer(40)
            ]),
            View::FitR(Rect::new(5.0, 20.0, 10.0, 40.0))
        );
        assert_eq!(view(vec![name("FitB")]), View::FitB);
        assert_eq!(
            view(vec![name("FitBH"), Object::Real(1.0)]),
            View::FitBH { top: Some(1.0) }
        );
        assert_eq!(view(vec![name("FitBV")]), View::FitBV { left: None });
    }

    #[test]
    fn tolerated_and_invalid_views() {
        let view = |items: Vec<Object>| {
            let mut array = vec![page_ref(10)];
            array.extend(items);
            explicit(array).unwrap().view
        };
        // Sin encuadre, desconocido o FitR incompleto: la página entera.
        assert_eq!(view(vec![]), View::Fit);
        assert_eq!(view(vec![name("Zoom")]), View::Fit);
        assert_eq!(view(vec![name("FitR"), Object::Integer(1)]), View::Fit);
        // Zoom 0 = conservar el actual.
        assert_eq!(
            view(vec![
                name("XYZ"),
                Object::Null,
                Object::Null,
                Object::Integer(0)
            ]),
            View::Xyz {
                left: None,
                top: None,
                zoom: None
            }
        );
    }

    #[test]
    fn page_references_and_indices() {
        assert_eq!(explicit(vec![page_ref(10)]).unwrap().page, 0);
        // Índice en lugar de referencia (escritores incorrectos).
        assert_eq!(explicit(vec![Object::Integer(1)]).unwrap().page, 1);
        assert_eq!(explicit(vec![Object::Integer(2)]), None);
        assert_eq!(explicit(vec![Object::Integer(-1)]), None);
        // Referencia a algo que no es una página del documento.
        assert_eq!(explicit(vec![page_ref(12)]), None);
        assert_eq!(explicit(vec![]), None);
        assert_eq!(explicit(vec![name("Fit")]), None);
    }

    #[test]
    fn dictionaries_and_names() {
        let mut dict = Dictionary::new();
        dict.insert(
            Name::from("D"),
            Object::Array(vec![page_ref(11), name("Fit")]),
        );
        let in_dict = with_resolver(None, |resolver| {
            resolver.destination(&Object::Dictionary(dict))
        });
        assert_eq!(in_dict.unwrap().page, 1);

        let mut named = NamedDestinations::default();
        named.entries.insert(
            b"cap1".to_vec(),
            Destination {
                page: 1,
                view: View::Fit,
            },
        );
        with_resolver(Some(&named), |resolver| {
            let by_string = Object::String(PdfString::literal(b"cap1".to_vec()));
            assert_eq!(resolver.destination(&by_string).unwrap().page, 1);
            assert_eq!(resolver.destination(&name("cap1")).unwrap().page, 1);
            assert_eq!(resolver.destination(&name("cap2")), None);
        });
        // Sin tabla de nombres (leyendo los propios destinos con nombre).
        with_resolver(None, |resolver| {
            assert_eq!(resolver.destination(&name("cap1")), None);
        });
    }

    fn action(entries: Vec<(&str, Object)>) -> Target {
        let mut dict = Dictionary::new();
        for (key, value) in entries {
            dict.insert(Name::from(key), value);
        }
        let mut item = Dictionary::new();
        item.insert(Name::from("A"), Object::Dictionary(dict));
        with_resolver(None, |resolver| resolver.target(&item)).unwrap()
    }

    fn string(text: &str) -> Object {
        Object::String(PdfString::literal(text.as_bytes()))
    }

    #[test]
    fn actions() {
        assert_eq!(
            action(vec![
                ("S", name("GoTo")),
                ("D", Object::Array(vec![page_ref(10), name("Fit")]))
            ]),
            Target::Destination(Destination {
                page: 0,
                view: View::Fit
            })
        );
        assert_eq!(
            action(vec![("S", name("GoTo")), ("D", string("nada"))]),
            Target::BrokenDestination
        );
        assert_eq!(
            action(vec![
                ("S", name("URI")),
                ("URI", string("https://example.org/ñ"))
            ]),
            Target::Uri("https://example.org/ñ".to_owned())
        );
        let mut spec = Dictionary::new();
        spec.insert(Name::from("F"), string("otro.pdf"));
        assert_eq!(
            action(vec![
                ("S", name("GoToR")),
                ("F", Object::Dictionary(spec)),
                (
                    "D",
                    Object::Array(vec![Object::Integer(4), name("FitH"), Object::Integer(10)])
                ),
                ("NewWindow", Object::Boolean(true)),
            ]),
            Target::RemoteFile {
                file: Some("otro.pdf".to_owned()),
                destination: Some(RemoteDestination::Page {
                    page: 4,
                    view: View::FitH { top: Some(10.0) }
                }),
                new_window: Some(true),
            }
        );
        assert_eq!(
            action(vec![
                ("S", name("GoToR")),
                ("F", string("a.pdf")),
                ("D", string("intro"))
            ]),
            Target::RemoteFile {
                file: Some("a.pdf".to_owned()),
                destination: Some(RemoteDestination::Named("intro".to_owned())),
                new_window: None,
            }
        );
        assert_eq!(
            action(vec![("S", name("Launch")), ("F", string("app.exe"))]),
            Target::Launch {
                file: Some("app.exe".to_owned())
            }
        );
        assert_eq!(
            action(vec![("S", name("Named")), ("N", name("NextPage"))]),
            Target::Named("NextPage".to_owned())
        );
        assert_eq!(action(vec![("S", name("JavaScript"))]), Target::JavaScript);
        assert_eq!(
            action(vec![("S", name("SubmitForm"))]),
            Target::Unsupported("SubmitForm".to_owned())
        );
        assert_eq!(action(vec![]), Target::Unsupported(String::new()));
    }

    #[test]
    fn action_wins_over_dest() {
        let mut item = Dictionary::new();
        let mut uri = Dictionary::new();
        uri.insert(Name::from("S"), name("URI"));
        uri.insert(Name::from("URI"), string("https://pdfu.dev"));
        item.insert(Name::from("A"), Object::Dictionary(uri));
        item.insert(Name::from("Dest"), Object::Array(vec![page_ref(10)]));
        let target = with_resolver(None, |resolver| resolver.target(&item));
        assert_eq!(target, Some(Target::Uri("https://pdfu.dev".to_owned())));

        let mut item = Dictionary::new();
        item.insert(Name::from("Dest"), Object::Array(vec![page_ref(99)]));
        let target = with_resolver(None, |resolver| resolver.target(&item));
        assert_eq!(target, Some(Target::BrokenDestination));
        assert_eq!(
            with_resolver(None, |resolver| resolver.target(&Dictionary::new())),
            None
        );
    }

    #[test]
    fn uri_encodings() {
        let uri = |bytes: &[u8]| {
            action(vec![
                ("S", name("URI")),
                ("URI", Object::String(PdfString::literal(bytes.to_vec()))),
            ])
        };
        assert_eq!(uri(b"http://a.b/\0"), Target::Uri("http://a.b/".to_owned()));
        assert_eq!(uri(b"\xFE\xFF\x00h\x00t"), Target::Uri("ht".to_owned()));
        // Latin-1/PDFDocEncoding: no es UTF-8.
        assert_eq!(uri(b"http://a/\xE9"), Target::Uri("http://a/é".to_owned()));
        assert_eq!(uri(b""), Target::Unsupported("URI".to_owned()));
    }
}
