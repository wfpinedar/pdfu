use crate::RenderError;

/// Lado máximo de un pixmap. Protege de PDFs que piden tamaños absurdos
/// (un `MediaBox` enorme con zoom alto agotaría la memoria).
pub const MAX_DIMENSION: u32 = 16_384;

/// Imagen RGBA de 8 bits por canal, sin premultiplicar, en filas de arriba abajo.
#[derive(Clone, PartialEq, Eq)]
pub struct Pixmap {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Pixmap {
    /// Crea un pixmap a partir de un búfer RGBA ya relleno.
    ///
    /// # Errors
    ///
    /// [`RenderError::InvalidSize`] o [`RenderError::BufferSizeMismatch`].
    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Result<Self, RenderError> {
        let expected = buffer_len(width, height)?;
        if data.len() != expected {
            return Err(RenderError::BufferSizeMismatch {
                expected,
                actual: data.len(),
            });
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    /// Crea un pixmap relleno de un solo color RGBA.
    ///
    /// # Errors
    ///
    /// [`RenderError::InvalidSize`].
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Result<Self, RenderError> {
        let len = buffer_len(width, height)?;
        let data = rgba.iter().copied().cycle().take(len).collect();
        Ok(Self {
            width,
            height,
            data,
        })
    }

    /// Ancho en píxeles.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Alto en píxeles.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Bytes RGBA.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Consume el pixmap y devuelve sus bytes RGBA.
    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    /// Color del píxel `(x, y)`, o `None` si está fuera.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = (y as usize * self.width as usize + x as usize) * 4;
        self.data.get(index..index + 4)?.try_into().ok()
    }
}

impl std::fmt::Debug for Pixmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pixmap")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

fn buffer_len(width: u32, height: u32) -> Result<usize, RenderError> {
    let valid = |side: u32| (1..=MAX_DIMENSION).contains(&side);
    if !valid(width) || !valid(height) {
        return Err(RenderError::InvalidSize { width, height });
    }
    // No desborda: 16384² × 4 = 1 GiB < usize::MAX en 64 bits.
    Ok(width as usize * height as usize * 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filled_pixmap_has_uniform_color() {
        let pixmap = Pixmap::filled(3, 2, [1, 2, 3, 255]).unwrap();
        assert_eq!(pixmap.data().len(), 3 * 2 * 4);
        assert_eq!(pixmap.pixel(0, 0), Some([1, 2, 3, 255]));
        assert_eq!(pixmap.pixel(2, 1), Some([1, 2, 3, 255]));
        assert_eq!(pixmap.pixel(3, 0), None);
        assert_eq!(pixmap.pixel(0, 2), None);
    }

    #[test]
    fn from_rgba_addresses_rows_top_down() {
        let mut data = vec![0; 2 * 2 * 4];
        data[12..16].copy_from_slice(&[9, 9, 9, 9]); // (1, 1)
        let pixmap = Pixmap::from_rgba(2, 2, data).unwrap();
        assert_eq!(pixmap.pixel(1, 1), Some([9, 9, 9, 9]));
        assert_eq!(pixmap.pixel(1, 0), Some([0, 0, 0, 0]));
    }

    #[test]
    fn rejects_wrong_buffer_length() {
        assert_eq!(
            Pixmap::from_rgba(2, 2, vec![0; 15]),
            Err(RenderError::BufferSizeMismatch {
                expected: 16,
                actual: 15
            })
        );
    }

    #[test]
    fn rejects_zero_and_oversized_dimensions() {
        for (width, height) in [(0, 1), (1, 0), (MAX_DIMENSION + 1, 1)] {
            assert_eq!(
                Pixmap::filled(width, height, [0; 4]),
                Err(RenderError::InvalidSize { width, height })
            );
        }
    }
}
