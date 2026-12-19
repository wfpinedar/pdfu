//! Pruebas del adaptador [`HayroRenderer`] a través del puerto
//! [`PageRenderer`]: tamaños, errores, contraseñas y uso desde varios hilos.

use std::path::{Path, PathBuf};

use pdfu_document::Document;
use pdfu_render::{
    HayroRenderer, MAX_DIMENSION, MAX_PAGE_SIDE, PageIndex, PageRenderer, PixelRect, Pixmap,
    RenderError, RenderRequest, page_pixel_size,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn open(name: &str) -> Document {
    Document::open(fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn open_with_password(name: &str, password: &str) -> Document {
    Document::open_with_password(fixture(name), password)
        .unwrap_or_else(|e| panic!("{name} [{password}]: {e}"))
}

fn request(page: u32, scale: f32) -> RenderRequest {
    RenderRequest::new(PageIndex(page), scale)
}

/// Hay algún píxel que no es blanco: la página tiene algo dibujado.
fn has_ink(pixmap: &Pixmap) -> bool {
    pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .any(|pixel| pixel[..3] != [255, 255, 255])
}

#[test]
fn pixmap_size_follows_the_page_model() {
    let document = open("render.pdf");
    let renderer = HayroRenderer::new();
    // 200 × 200; girada 90° (100 × 200); CropBox de 200 × 100; /UserUnit 2.
    let expected: [(u32, u32); 4] = [(200, 200), (100, 200), (200, 100), (200, 100)];
    for (page, &(width, height)) in (0..).zip(&expected) {
        // Escalas 0,5, 1 y 1,5: los tamaños esperados son enteros exactos.
        for halves in 1..=3_u16 {
            let scale = f32::from(halves) / 2.0;
            let pixmap = renderer.render(&document, &request(page, scale)).unwrap();
            let model = document.page(page as usize).unwrap().size();
            assert_eq!(model, (f64::from(width), f64::from(height)));
            assert_eq!(
                (pixmap.width(), pixmap.height()),
                (
                    width * u32::from(halves) / 2,
                    height * u32::from(halves) / 2
                ),
                "page {} at {scale}",
                page + 1
            );
            assert!(has_ink(&pixmap), "page {} at {scale}", page + 1);
        }
    }
}

#[test]
fn tiny_scales_give_at_least_one_pixel() {
    let document = open("render.pdf");
    let pixmap = HayroRenderer::new()
        .render(&document, &request(0, 0.0001))
        .unwrap();
    assert_eq!((pixmap.width(), pixmap.height()), (1, 1));
}

#[test]
fn invalid_requests_are_rejected() {
    let document = open("minimal.pdf");
    let renderer = HayroRenderer::new();
    assert_eq!(
        renderer.render(&document, &request(1, 1.0)),
        Err(RenderError::PageOutOfRange(PageIndex(1)))
    );
    assert_eq!(
        renderer.render(&document, &request(u32::MAX, 1.0)),
        Err(RenderError::PageOutOfRange(PageIndex(u32::MAX)))
    );
    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        match renderer.render(&document, &request(0, scale)) {
            Err(RenderError::InvalidScale(s)) => assert_eq!(s.to_bits(), scale.to_bits()),
            other => panic!("scale {scale}: {other:?}"),
        }
    }
    // Carta US (612 × 792 pt) a 100 píxeles por punto se sale de MAX_DIMENSION.
    assert_eq!(
        renderer.render(&document, &request(0, 100.0)),
        Err(RenderError::InvalidSize {
            width: 61_200,
            height: 79_200
        })
    );
    // A 20 píxeles por punto todavía cabe (792 × 20 = 15 840).
    let pixmap = renderer.render(&document, &request(0, 20.0)).unwrap();
    assert_eq!((pixmap.width(), pixmap.height()), (12_240, 15_840));
    assert!(pixmap.height() <= MAX_DIMENSION);
}

#[test]
fn a_page_hayro_would_clip_to_nothing_is_an_error() {
    // MediaBox sin área: el modelo dice Carta US, pero hayro recortaría el
    // dibujo a la caja vacía y la página saldría en blanco.
    let document = open("render.pdf");
    assert_eq!(document.page(4).unwrap().size(), (612.0, 792.0));
    match HayroRenderer::new().render(&document, &request(4, 1.0)) {
        Err(RenderError::Engine(message)) => {
            assert!(message.contains("empty box"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn encrypted_documents_render_with_their_password() {
    let cases = [
        ("encrypted-rc4-40.pdf", ""),
        ("encrypted-rc4-128.pdf", "usuario"),
        ("encrypted-rc4-128.pdf", "propietario"),
        ("encrypted-aes-128.pdf", ""),
        ("encrypted-aes-256.pdf", ""),
        ("encrypted-aes-256.pdf", "propietario"),
        ("encrypted-aes-256-password.pdf", "contraseña"),
        // Con un guion blando, que SASLprep elimina: hayro recibe la
        // contraseña ya normalizada que aceptó pdfu.
        ("encrypted-aes-256-password.pdf", "contra\u{AD}seña"),
        ("encrypted-aes-256-password.pdf", "propietario"),
    ];
    let renderer = HayroRenderer::new();
    for (name, password) in cases {
        let document = open_with_password(name, password);
        let pixmap = renderer
            .render(&document, &request(0, 0.25))
            .unwrap_or_else(|e| panic!("{name} [{password}]: {e}"));
        assert!(has_ink(&pixmap), "{name} [{password}]: blank page");
    }
}

#[test]
fn attachment_only_encryption_needs_the_attachment_password() {
    // Limitación conocida de hayro (ver ADR 0010): aunque el documento no
    // está cifrado (solo el adjunto), hayro exige autenticarse.
    let renderer = HayroRenderer::new();
    let document = open("encrypted-attachment.pdf");
    match renderer.render(&document, &request(0, 0.25)) {
        Err(RenderError::Engine(message)) => assert!(message.contains("decrypt"), "{message}"),
        other => panic!("{other:?}"),
    }
    let document = open_with_password("encrypted-attachment.pdf", "adjunto");
    let pixmap = renderer.render(&document, &request(0, 0.25)).unwrap();
    assert!(has_ink(&pixmap));
}

#[test]
fn one_renderer_serves_several_documents() {
    let minimal = open("minimal.pdf");
    let shapes = open("render.pdf");
    let renderer = HayroRenderer::new();
    let first = renderer.render(&minimal, &request(0, 0.5)).unwrap();
    let other = renderer.render(&shapes, &request(0, 0.5)).unwrap();
    let again = renderer.render(&minimal, &request(0, 0.5)).unwrap();
    assert_eq!((other.width(), other.height()), (100, 100));
    assert_eq!(first, again);
}

#[test]
fn parallel_renders_match_sequential_ones() {
    let document = open("render.pdf");
    let renderer = HayroRenderer::new();
    let sequential: Vec<Pixmap> = (0..4)
        .map(|page| renderer.render(&document, &request(page, 1.0)).unwrap())
        .collect();
    let parallel: Vec<Pixmap> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|page| {
                let (renderer, document) = (&renderer, &document);
                scope.spawn(move || renderer.render(document, &request(page, 1.0)).unwrap())
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(sequential, parallel);
}

/// Une los tiles en un pixmap del tamaño de la página.
fn stitch(width: u32, height: u32, tiles: &[(PixelRect, Pixmap)]) -> Pixmap {
    let row = width as usize * 4;
    let mut data = vec![0; row * height as usize];
    for (rect, tile) in tiles {
        assert_eq!((tile.width(), tile.height()), (rect.width, rect.height));
        let tile_row = rect.width as usize * 4;
        for (y, line) in tile.data().chunks_exact(tile_row).enumerate() {
            let start = (rect.y as usize + y) * row + rect.x as usize * 4;
            data[start..start + tile_row].copy_from_slice(line);
        }
    }
    Pixmap::from_rgba(width, height, data).unwrap_or_else(|e| panic!("stitched page: {e}"))
}

/// Mayor diferencia de un canal entre dos pixmaps del mismo tamaño.
fn max_difference(a: &Pixmap, b: &Pixmap) -> u8 {
    a.data()
        .iter()
        .zip(b.data())
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

#[test]
fn tiles_stitch_into_the_full_page() {
    let document = open("render.pdf");
    let renderer = HayroRenderer::new();
    for page in 0..4 {
        // Una escala que no da píxeles enteros en los bordes de los tiles.
        for scale in [1.0_f32, 1.37] {
            let full = renderer.render(&document, &request(page, scale)).unwrap();
            let (width, height) = page_pixel_size(&document, PageIndex(page), scale).unwrap();
            assert_eq!((full.width(), full.height()), (width, height));
            let tiles: Vec<(PixelRect, Pixmap)> = PixelRect::tiles(width, height, 64)
                .map(|rect| {
                    let tile = renderer
                        .render(&document, &request(page, scale).with_region(rect))
                        .unwrap();
                    (rect, tile)
                })
                .collect();
            assert!(tiles.len() > 1);
            let stitched = stitch(width, height, &tiles);
            // A escala 1 coinciden exactamente; con escalas fraccionarias el
            // desplazamiento cambia el redondeo de algún canal en 1 nivel.
            let difference = max_difference(&full, &stitched);
            assert!(
                difference <= 1,
                "page {} at {scale}: tiles differ by {difference}",
                page + 1
            );
        }
    }
}

#[test]
fn regions_allow_pages_larger_than_one_pixmap() {
    let document = open("minimal.pdf");
    let renderer = HayroRenderer::new();
    // 2304 ppp: 19 584 × 25 344 px, más que MAX_DIMENSION.
    let scale = 32.0;
    let (width, height) = page_pixel_size(&document, PageIndex(0), scale).unwrap();
    assert_eq!((width, height), (19_584, 25_344));
    assert_eq!(
        renderer.render(&document, &request(0, scale)),
        Err(RenderError::InvalidSize { width, height })
    );
    // La esquina inferior derecha y la línea de texto (72, 720 pt, que a esta
    // escala queda en x ≥ 2304, y ≈ (792 − 720) × 32 = 2304).
    let corner = PixelRect {
        x: width - 100,
        y: height - 50,
        width: 100,
        height: 50,
    };
    let tile = renderer
        .render(&document, &request(0, scale).with_region(corner))
        .unwrap();
    assert_eq!((tile.width(), tile.height()), (100, 50));
    assert!(!has_ink(&tile), "the corner of the page is blank");
    let text = PixelRect {
        x: 2304,
        y: 1600,
        width: 4096,
        height: 1024,
    };
    let tile = renderer
        .render(&document, &request(0, scale).with_region(text))
        .unwrap();
    assert!(has_ink(&tile), "the text is drawn");
}

#[test]
fn invalid_regions_are_rejected() {
    let document = open("render.pdf");
    let renderer = HayroRenderer::new();
    let (page_width, page_height) = (200, 200);
    let regions = [
        PixelRect {
            x: 0,
            y: 0,
            width: 0,
            height: 10,
        },
        PixelRect {
            x: 0,
            y: 0,
            width: 10,
            height: 0,
        },
        PixelRect {
            x: 150,
            y: 0,
            width: 51,
            height: 10,
        },
        PixelRect {
            x: 0,
            y: 200,
            width: 1,
            height: 1,
        },
        PixelRect {
            x: u32::MAX,
            y: 0,
            width: 2,
            height: 2,
        },
    ];
    for region in regions {
        assert_eq!(
            renderer.render(&document, &request(0, 1.0).with_region(region)),
            Err(RenderError::InvalidRegion {
                region,
                page_width,
                page_height
            }),
            "{region:?}"
        );
    }
    // Una región mayor que MAX_DIMENSION, aunque quepa en la página.
    let scale = 100.0;
    let region = PixelRect::sized(MAX_DIMENSION + 1, 10);
    assert!(matches!(
        renderer.render(&document, &request(0, scale).with_region(region)),
        Err(RenderError::InvalidRegion { .. })
    ));
    // Una página mayor que MAX_PAGE_SIDE no se puede dibujar ni por regiones.
    // 200 pt × 10 486 = 2 097 200 px, el doble de MAX_PAGE_SIDE.
    let scale = 10_486.0;
    assert!(200.0 * f64::from(scale) > 2.0 * f64::from(MAX_PAGE_SIDE) - 1.0);
    assert!(matches!(
        renderer.render(
            &document,
            &request(0, scale).with_region(PixelRect::sized(1, 1))
        ),
        Err(RenderError::InvalidSize { .. })
    ));
}
