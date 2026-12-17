//! Marcadores, destinos y destinos con nombre.
//!
//! Las páginas esperadas coinciden con las de `pdftohtml -xml` y
//! `pdfinfo -dests` (poppler) sobre los mismos archivos.

use std::path::PathBuf;

use pdfu_document::{
    Destination, Document, MAX_OUTLINE_DEPTH, NamedDestinations, OutlineItem, Rect,
    RemoteDestination, Target, View,
};

fn open(name: &str) -> Document {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    Document::open(path).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn titles(items: &[OutlineItem]) -> Vec<&str> {
    items.iter().map(|item| item.title.as_str()).collect()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "se compara directamente con `OutlineItem::target`"
)]
fn page(index: usize, view: View) -> Option<Target> {
    Some(Target::Destination(Destination { page: index, view }))
}

#[test]
fn outline_structure_and_style() {
    let document = open("outline.pdf");
    let outline = document.outline();
    assert_eq!(
        titles(outline),
        [
            "Capítulo 1",
            "Capítulo 2",
            "Destino roto",
            "Siguiente página"
        ]
    );
    let [first, second, ..] = outline else {
        panic!("{outline:?}");
    };
    assert_eq!(titles(&first.children), ["Sección 1.1", "Sección 1.2"]);
    assert_eq!(titles(&second.children), ["Sitio web", "Otro documento"]);
    assert!(first.open);
    assert!(!second.open);
    assert_eq!(first.color, Some([1.0, 0.0, 0.0]));
    assert!(first.bold && !first.italic);
    assert!(second.italic && !second.bold);
    assert_eq!(second.color, None);
    let total: usize = outline.iter().map(|item| 1 + item.descendant_count()).sum();
    assert_eq!(total, 8);
}

#[test]
fn every_kind_of_target() {
    let document = open("outline.pdf");
    let outline = document.outline();
    let (chapter1, chapter2) = (&outline[0], &outline[1]);

    assert_eq!(chapter1.target, page(0, View::Fit));
    // Nombre en string, por el árbol de nombres, dentro de << /D … >>.
    assert_eq!(
        chapter1.children[0].target,
        page(
            1,
            View::Xyz {
                left: Some(72.0),
                top: Some(700.0),
                zoom: None
            }
        )
    );
    // Nombre PDF, por el diccionario /Dests de PDF 1.1.
    assert_eq!(
        chapter1.children[1].target,
        page(2, View::FitH { top: Some(500.0) })
    );
    assert_eq!(
        chapter2.target,
        page(3, View::FitR(Rect::new(10.0, 20.0, 300.0, 400.0)))
    );
    assert_eq!(
        chapter2.children[0].target,
        Some(Target::Uri("https://example.org/pdfu".to_owned()))
    );
    assert_eq!(
        chapter2.children[1].target,
        Some(Target::RemoteFile {
            file: Some("anexo.pdf".to_owned()),
            destination: Some(RemoteDestination::Page {
                page: 0,
                view: View::Fit
            }),
            new_window: Some(true),
        })
    );
    assert_eq!(outline[2].target, Some(Target::BrokenDestination));
    assert_eq!(
        outline[3].target,
        Some(Target::Named("NextPage".to_owned()))
    );
}

#[test]
fn named_destinations_from_the_tree_and_the_old_dictionary() {
    let document = open("outline.pdf");
    let named = document.named_destinations();
    let pages_by_name: Vec<(&[u8], usize)> = named
        .iter()
        .map(|(name, destination)| (name, destination.page))
        .collect();
    // «inicio» está en los dos: gana el árbol (página 1, no 2).
    assert_eq!(
        pages_by_name,
        [
            (&b"cap2"[..], 3),
            (b"inicio", 0),
            (b"sec11", 1),
            (b"viejo", 2)
        ]
    );
    assert_eq!(named.invalid_count(), 1);
    assert_eq!(named.get(b"cap2").unwrap().view, View::FitB);
    assert!(named.get(b"no-existe").is_none());
}

#[test]
fn page_index_by_object() {
    let document = open("outline.pdf");
    let ids: Vec<_> = document
        .pages()
        .iter()
        .map(|page| page.id().unwrap())
        .collect();
    for (index, id) in ids.into_iter().enumerate() {
        assert_eq!(document.page_index(id), Some(index));
    }
    let catalog = document
        .file()
        .trailer()
        .get(b"Root")
        .unwrap()
        .as_reference();
    assert_eq!(document.page_index(catalog.unwrap()), None);
}

#[test]
fn cycles_dangling_links_and_deep_nesting() {
    let document = open("broken-outline.pdf");
    let outline = document.outline();
    assert_eq!(titles(outline), ["Ciclo", "Vuelve"]);
    // El /First de «Antecesor» vuelve a «Ciclo» y su /Next no existe.
    assert_eq!(titles(&outline[0].children), ["Antecesor"]);
    assert_eq!(outline[0].children[0].children, Vec::<OutlineItem>::new());
    // Destino sin encuadre: la página entera.
    assert_eq!(outline[0].target, page(0, View::Fit));
    assert_eq!(outline[1].target, None);

    // «Profundo N» está en el nivel N; se leen los niveles 0 a 63.
    let mut deepest = &outline[1];
    let mut depth = 0;
    while let Some(child) = deepest.children.first() {
        deepest = child;
        depth += 1;
    }
    assert_eq!(depth, MAX_OUTLINE_DEPTH - 1);
    assert_eq!(deepest.title, format!("Profundo {depth}"));
}

#[test]
fn documents_without_outline() {
    let document = open("minimal.pdf");
    assert_eq!(document.outline(), Vec::<OutlineItem>::new());
    assert_eq!(*document.named_destinations(), NamedDestinations::default());
}

#[test]
fn outline_is_read_once_and_shared_by_clones() {
    let document = open("outline.pdf");
    let copy = document.clone();
    assert!(std::ptr::eq(document.outline(), copy.outline()));
}
