//! Árbol de páginas de punta a punta con los fixtures de `tests/fixtures/`.
#![allow(
    clippy::float_cmp,
    reason = "valores enteros, exactos en f64 (allow y no expect: clippy 1.92 avisa y versiones posteriores no)"
)]

use pdfu_document::{Document, DocumentError, Page, Rect, Rotation};
use pdfu_syntax::{Object, ObjectId};

fn open(name: &str) -> Document {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    Document::open(&path).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn id(number: u32) -> ObjectId {
    ObjectId::new(number, 0)
}

const A4: Rect = Rect {
    left: 0.0,
    bottom: 0.0,
    right: 595.0,
    top: 842.0,
};

fn ids(document: &Document) -> Vec<Option<ObjectId>> {
    document.pages().iter().map(Page::id).collect()
}

#[test]
fn single_page_documents() {
    for name in [
        "minimal.pdf",
        "incremental.pdf",
        "xref-stream.pdf",
        "hybrid.pdf",
    ] {
        let document = open(name);
        assert_eq!(document.page_count(), 1, "{name}");
        let page = document.page(0).unwrap();
        assert_eq!(page.media_box(), Rect::LETTER, "{name}");
        assert_eq!(page.size(), (612.0, 792.0), "{name}");
        assert!(!document.pages_recovered(), "{name}");
    }
}

#[test]
fn pages_follow_kids_order_depth_first() {
    let document = open("page-tree.pdf");
    assert_eq!(
        ids(&document),
        [Some(id(3)), Some(id(6)), Some(id(7)), Some(id(5))]
    );
    assert!(!document.pages_recovered());
    assert!(document.page(4).is_none());
}

#[test]
fn attributes_are_inherited_and_overridden() {
    let document = open("page-tree.pdf");
    let [p3, p6, p7, p5] = document.pages() else {
        panic!("4 pages expected");
    };

    // 3: todo heredado de la raíz.
    assert_eq!(p3.media_box(), Rect::LETTER);
    assert_eq!(p3.crop_box(), Rect::LETTER);
    assert_eq!(p3.rotation(), Rotation::Deg90);
    assert_eq!(p3.resources(), Some(&Object::Reference(id(10))));
    assert_eq!(p3.size(), (792.0, 612.0));

    // 6: MediaBox A4 (con un elemento indirecto) y Rotate 0 del nodo 4;
    // CropBox propio; Resources de la raíz.
    assert_eq!(p6.media_box(), A4);
    assert_eq!(p6.crop_box(), Rect::new(10.0, 10.0, 585.0, 832.0));
    assert_eq!(p6.rotation(), Rotation::Deg0);
    assert_eq!(p6.resources(), Some(&Object::Reference(id(10))));
    assert_eq!(p6.size(), (575.0, 822.0));

    // 7: MediaBox propio con las esquinas al revés y Rotate -90.
    assert_eq!(p7.media_box(), Rect::new(0.0, 0.0, 842.0, 595.0));
    assert_eq!(p7.rotation(), Rotation::Deg270);
    assert_eq!(p7.size(), (595.0, 842.0));

    // 5: Resources propio, CropBox recortado por el MediaBox y UserUnit 2.
    assert_eq!(p5.resources(), Some(&Object::Reference(id(11))));
    assert_eq!(p5.crop_box(), Rect::new(0.0, 0.0, 300.0, 400.0));
    assert_eq!(p5.rotation(), Rotation::Deg180);
    assert_eq!(p5.user_unit(), 2.0);
    assert_eq!(p5.size(), (600.0, 800.0));
}

#[test]
fn page_dictionaries_are_kept_without_inheritance() {
    let document = open("page-tree.pdf");
    let page = document.page(0).unwrap();
    assert_eq!(
        page.dict().get(b"Contents"),
        Some(&Object::Reference(id(12)))
    );
    assert!(page.dict().get(b"MediaBox").is_none());
}

#[test]
fn broken_tree_keeps_every_readable_page() {
    let document = open("broken-page-tree.pdf");

    // Sin repetir la 3, sin volver a la raíz, sin el objeto 99, la cadena ni
    // el nodo 5 vacío; con la página directa (sin id) y la del nodo sin /Type.
    assert_eq!(
        ids(&document),
        [Some(id(3)), Some(id(4)), None, Some(id(7))]
    );
    assert!(!document.pages_recovered());

    let pages = document.pages();
    assert_eq!(pages[0].media_box(), A4);
    // 4: Rotate 45 y MediaBox inválidos se ignoran: queda lo heredado.
    assert_eq!(pages[1].media_box(), A4);
    assert_eq!(pages[1].rotation(), Rotation::Deg0);
    assert_eq!(pages[2].media_box(), Rect::new(0.0, 0.0, 100.0, 100.0));
    // 7: MediaBox propio sin área: Carta US, como los lectores habituales.
    assert_eq!(pages[3].media_box(), Rect::LETTER);
}

#[test]
fn kids_pointing_to_a_single_node() {
    let document = open("single-kid-page-tree.pdf");

    assert!(!document.pages_recovered());
    assert_eq!(ids(&document), [Some(id(4)), Some(id(6))]);
    let pages = document.pages();
    assert_eq!(pages[0].media_box(), A4);
    assert_eq!(pages[0].rotation(), Rotation::Deg0);
    // La hoja hereda a través del /Kids que no es un array.
    assert_eq!(pages[1].media_box(), A4);
    assert_eq!(pages[1].rotation(), Rotation::Deg90);
}

#[test]
fn unusable_tree_falls_back_to_page_objects() {
    let document = open("no-page-tree.pdf");

    assert!(document.pages_recovered());
    assert_eq!(ids(&document), [Some(id(3)), Some(id(4)), Some(id(5))]);
    let pages = document.pages();
    // Heredan del nodo 2 por /Parent aunque nadie llegue a él desde el catálogo.
    assert_eq!(pages[0].media_box(), A4);
    assert_eq!(pages[0].rotation(), Rotation::Deg90);
    assert_eq!(pages[1].media_box(), Rect::new(0.0, 0.0, 200.0, 200.0));
    assert_eq!(pages[1].rotation(), Rotation::Deg90);
    // 5 es su propio padre: no hereda nada y no se cuelga.
    assert_eq!(pages[2].media_box(), Rect::LETTER);
    assert_eq!(pages[2].rotation(), Rotation::Deg0);
}

#[test]
fn modern_and_recovered_files_have_their_pages() {
    for name in [
        "object-streams.pdf",
        "no-xref.pdf",
        "broken-objstm.pdf",
        "shifted-offsets.pdf",
    ] {
        assert_eq!(open(name).page_count(), 1, "{name}");
    }
}

#[test]
fn trailer_without_a_catalog_is_an_error() {
    // Se reconstruye la xref, pero no hay catálogo: falla `File::parse`.
    let error = Document::from_bytes(b"%PDF-1.7\n1 0 obj 42 endobj\n".to_vec()).unwrap_err();
    assert!(matches!(error, DocumentError::Syntax(_)), "{error:?}");

    // /Root que no es un diccionario.
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let offset = pdf.len();
    pdf.extend_from_slice(b"1 0 obj 42 endobj\n");
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!(
            "xref\n0 2\n0000000000 65535 f \n{offset:010} 00000 n \n\
             trailer\n<< /Size 2 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .as_bytes(),
    );
    let error = Document::from_bytes(pdf).unwrap_err();
    assert!(matches!(error, DocumentError::InvalidCatalog), "{error:?}");
}

#[test]
fn documents_are_cheap_to_share_across_threads() {
    let document = open("page-tree.pdf");
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let document = document.clone();
            std::thread::spawn(move || document.pages().iter().map(Page::size).collect::<Vec<_>>())
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.join().unwrap().len(), 4);
    }
}
