//! Etiquetas de página (`/PageLabels`) sobre los fixtures.

use pdfu_document::{Document, LabelRange, NumberingStyle};

fn open(name: &str) -> Document {
    let path = format!("{}/../../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    Document::open(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn labels(document: &Document) -> Vec<Option<String>> {
    (0..document.page_count())
        .map(|index| document.page_label(index))
        .collect()
}

#[test]
fn every_page_gets_its_label() {
    let document = open("page-labels.pdf");
    assert_eq!(document.page_count(), 36);

    let mut expected: Vec<String> = ["i", "ii", "Cap. 5", "Cap. 6"].map(String::from).to_vec();
    expected.extend(('a'..='z').map(|letter| format!("Anexo ñ-{letter}")));
    expected
        .extend(["Anexo ñ-aa", "Anexo ñ-bb", "Portada", "MCMXCIX", "1", "Z-"].map(String::from));
    let expected: Vec<_> = expected.into_iter().map(Some).collect();
    assert_eq!(labels(&document), expected);
    assert_eq!(document.page_label(36), None);
}

#[test]
fn ranges_are_sorted_and_invalid_entries_counted() {
    let document = open("page-labels.pdf");
    let labels = document.page_labels();

    let starts: Vec<_> = labels.ranges().iter().map(|range| range.start).collect();
    assert_eq!(starts, [0, 2, 4, 32, 33, 34, 35]);
    assert_eq!(
        labels.ranges()[1],
        LabelRange {
            start: 2,
            style: Some(NumberingStyle::Decimal),
            prefix: "Cap. ".to_owned(),
            first_number: 5,
        },
        "the first entry for page 2 wins over the repeated one"
    );
    assert_eq!(labels.ranges()[3].style, None, "/P without /S");
    assert_eq!(labels.ranges()[5].first_number, 1, "/St 0 is invalid");
    assert_eq!(labels.ranges()[6].style, None, "unknown /S");
    // Repetida, fuera de rango, negativa, clave de texto y valor que no es
    // un diccionario.
    assert_eq!(labels.invalid_count(), 5);
}

#[test]
fn documents_without_labels() {
    let document = open("outline.pdf");
    assert!(document.page_labels().is_empty());
    assert_eq!(labels(&document), [None, None, None, None]);
}
