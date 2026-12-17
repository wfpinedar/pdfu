//! Fechas de los metadatos: el formato PDF (§7.9.4) y el ISO 8601 de XMP.

use std::fmt;

/// Fecha y hora de un documento, con la zona horaria si se conoce.
///
/// Se escribe en ISO 8601 (`2026-12-17T10:30:00-05:00`). Los componentes
/// ausentes toman sus valores por defecto (mes y día 1, hora 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PdfDate {
    /// Año (0 a 9999).
    pub year: u16,
    /// Mes (1 a 12).
    pub month: u8,
    /// Día (1 a 31).
    pub day: u8,
    /// Hora (0 a 23).
    pub hour: u8,
    /// Minuto (0 a 59).
    pub minute: u8,
    /// Segundo (0 a 59).
    pub second: u8,
    /// Diferencia con UTC en minutos; `None` si no se indica (hora local
    /// desconocida).
    pub utc_offset_minutes: Option<i16>,
}

impl PdfDate {
    /// Lee una fecha PDF: `D:AAAAMMDDHHmmSSOHH'mm`, donde todo lo que sigue al
    /// año es opcional y `O` es `Z`, `+` o `-` (§7.9.4).
    ///
    /// Tolera la falta del prefijo `D:`, espacios alrededor, el apóstrofo
    /// final (de PDF 1.x) y su ausencia, y basura tras la fecha; una zona
    /// ilegible se descarta. `None` si no empieza por un año de 4 cifras o
    /// algún componente de la fecha o la hora está fuera de rango.
    ///
    /// ```
    /// use pdfu_document::PdfDate;
    ///
    /// let date = PdfDate::parse_pdf("D:20261217103000-05'00'").unwrap();
    /// assert_eq!(date.to_string(), "2026-12-17T10:30:00-05:00");
    /// assert_eq!(PdfDate::parse_pdf("D:2026").unwrap().to_string(), "2026-01-01T00:00:00");
    /// ```
    pub fn parse_pdf(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix("D:").unwrap_or(text).trim_start();
        let mut cursor = Cursor::new(text);
        let year = cursor.digits(4)?;
        let mut date = Self::from_year(year)?;
        // Cada componente es opcional, pero solo si faltan también los siguientes.
        let fields: [(&mut u8, u8, u8); 5] = [
            (&mut date.month, 1, 12),
            (&mut date.day, 1, 31),
            (&mut date.hour, 0, 23),
            (&mut date.minute, 0, 59),
            (&mut date.second, 0, 59),
        ];
        for (field, min, max) in fields {
            let Some(value) = cursor.digits(2) else { break };
            *field = in_range(value, min, max)?;
        }
        date.utc_offset_minutes = match cursor.next() {
            Some('Z' | 'z') => Some(0),
            Some(sign @ ('+' | '-')) => cursor.offset(sign, '\''),
            _ => None,
        };
        Some(date)
    }

    /// Lee una fecha ISO 8601 como las de XMP: `AAAA`, `AAAA-MM`, `AAAA-MM-DD`
    /// y, opcionalmente, `THH:MM`, `:SS`, fracción de segundo (se descarta) y
    /// zona (`Z` o `±HH:MM`).
    ///
    /// ```
    /// use pdfu_document::PdfDate;
    ///
    /// let date = PdfDate::parse_iso8601("2026-12-17T10:30:00.25Z").unwrap();
    /// assert_eq!(date.to_string(), "2026-12-17T10:30:00Z");
    /// ```
    pub fn parse_iso8601(text: &str) -> Option<Self> {
        let mut cursor = Cursor::new(text.trim());
        let mut date = Self::from_year(cursor.digits(4)?)?;
        if cursor.eat('-') {
            date.month = in_range(cursor.digits(2)?, 1, 12)?;
            if cursor.eat('-') {
                date.day = in_range(cursor.digits(2)?, 1, 31)?;
            }
        }
        if cursor.eat('T') || cursor.eat(' ') {
            date.hour = in_range(cursor.digits(2)?, 0, 23)?;
            cursor.expect(':')?;
            date.minute = in_range(cursor.digits(2)?, 0, 59)?;
            if cursor.eat(':') {
                date.second = in_range(cursor.digits(2)?, 0, 60)?.min(59);
                if cursor.eat('.') || cursor.eat(',') {
                    while cursor.peek().is_some_and(|c| c.is_ascii_digit()) {
                        cursor.next();
                    }
                }
            }
            date.utc_offset_minutes = match cursor.next() {
                Some('Z' | 'z') => Some(0),
                Some(sign @ ('+' | '-')) => Some(cursor.offset(sign, ':')?),
                None => None,
                Some(_) => return None,
            };
        }
        cursor.at_end().then_some(date)
    }

    fn from_year(year: u32) -> Option<Self> {
        Some(Self {
            year: u16::try_from(year).ok()?,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            utc_offset_minutes: None,
        })
    }
}

impl fmt::Display for PdfDate {
    /// ISO 8601; sin zona si no se conoce.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )?;
        match self.utc_offset_minutes {
            None => Ok(()),
            Some(0) => f.write_str("Z"),
            Some(offset) => {
                let sign = if offset < 0 { '-' } else { '+' };
                let offset = offset.unsigned_abs();
                write!(f, "{sign}{:02}:{:02}", offset / 60, offset % 60)
            }
        }
    }
}

fn in_range(value: u32, min: u8, max: u8) -> Option<u8> {
    u8::try_from(value)
        .ok()
        .filter(|value| (min..=max).contains(value))
}

/// Lector de caracteres con las operaciones que necesitan las fechas.
struct Cursor<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            chars: text.chars().peekable(),
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.chars.peek().copied()
    }

    fn next(&mut self) -> Option<char> {
        self.chars.next()
    }

    /// Consume `c` si es el siguiente carácter.
    fn eat(&mut self, c: char) -> bool {
        self.chars.next_if_eq(&c).is_some()
    }

    fn expect(&mut self, c: char) -> Option<()> {
        self.eat(c).then_some(())
    }

    fn at_end(&mut self) -> bool {
        self.chars.peek().is_none()
    }

    /// Zona tras su signo: `HH`, opcionalmente seguido de `separator` y
    /// `mm`, en minutos.
    fn offset(&mut self, sign: char, separator: char) -> Option<i16> {
        let hours = in_range(self.digits(2)?, 0, 23)?;
        self.eat(separator);
        let minutes = match self.digits(2) {
            Some(minutes) => in_range(minutes, 0, 59)?,
            None => 0,
        };
        let total = i16::from(hours) * 60 + i16::from(minutes);
        Some(if sign == '-' { -total } else { total })
    }

    /// Exactamente `count` dígitos decimales; no consume nada si no los hay.
    fn digits(&mut self, count: usize) -> Option<u32> {
        let mut lookahead = self.chars.clone();
        let mut value = 0u32;
        for _ in 0..count {
            let digit = lookahead.next()?.to_digit(10)?;
            value = value * 10 + digit;
        }
        self.chars = lookahead;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn pdf(text: &str) -> Option<String> {
        PdfDate::parse_pdf(text).map(|date| date.to_string())
    }

    fn iso(text: &str) -> Option<String> {
        PdfDate::parse_iso8601(text).map(|date| date.to_string())
    }

    #[test]
    fn pdf_dates_with_every_precision() {
        assert_eq!(pdf("D:2026").as_deref(), Some("2026-01-01T00:00:00"));
        assert_eq!(pdf("D:202612").as_deref(), Some("2026-12-01T00:00:00"));
        assert_eq!(pdf("D:20261217").as_deref(), Some("2026-12-17T00:00:00"));
        assert_eq!(pdf("D:2026121710").as_deref(), Some("2026-12-17T10:00:00"));
        assert_eq!(
            pdf("D:20261217103059").as_deref(),
            Some("2026-12-17T10:30:59")
        );
    }

    #[test]
    fn pdf_time_zones() {
        assert_eq!(
            pdf("D:20261217103000Z").as_deref(),
            Some("2026-12-17T10:30:00Z")
        );
        assert_eq!(
            pdf("D:20261217103000Z00'00'").as_deref(),
            Some("2026-12-17T10:30:00Z")
        );
        assert_eq!(
            pdf("D:20261217103000+01'00'").as_deref(),
            Some("2026-12-17T10:30:00+01:00")
        );
        assert_eq!(
            pdf("D:20261217103000-05'30").as_deref(),
            Some("2026-12-17T10:30:00-05:30")
        );
        assert_eq!(
            pdf("D:20261217103000+0200").as_deref(),
            Some("2026-12-17T10:30:00+02:00")
        );
        assert_eq!(
            pdf("D:20261217103000-08").as_deref(),
            Some("2026-12-17T10:30:00-08:00")
        );
    }

    #[test]
    fn pdf_dates_tolerate_common_deviations() {
        assert_eq!(pdf(" 20261217 ").as_deref(), Some("2026-12-17T00:00:00"));
        assert_eq!(pdf("D: 20261217").as_deref(), Some("2026-12-17T00:00:00"));
        assert_eq!(
            pdf("D:20261217103000 basura").as_deref(),
            Some("2026-12-17T10:30:00")
        );
        // Zona ilegible: se descarta.
        assert_eq!(
            pdf("D:20261217103000+").as_deref(),
            Some("2026-12-17T10:30:00")
        );
        assert_eq!(
            pdf("D:20261217103000+25'00'").as_deref(),
            Some("2026-12-17T10:30:00")
        );
    }

    #[test]
    fn invalid_pdf_dates() {
        assert_eq!(pdf(""), None);
        assert_eq!(pdf("D:26"), None);
        assert_eq!(pdf("ayer"), None);
        assert_eq!(pdf("D:20261317"), None);
        assert_eq!(pdf("D:20261200"), None);
        assert_eq!(pdf("D:20261217250000"), None);
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso("2026").as_deref(), Some("2026-01-01T00:00:00"));
        assert_eq!(iso("2026-12-17").as_deref(), Some("2026-12-17T00:00:00"));
        assert_eq!(
            iso("2026-12-17T10:30").as_deref(),
            Some("2026-12-17T10:30:00")
        );
        assert_eq!(
            iso("2026-12-17T10:30:05-05:00").as_deref(),
            Some("2026-12-17T10:30:05-05:00")
        );
        assert_eq!(
            iso("2026-12-17T10:30:05.123+01:00").as_deref(),
            Some("2026-12-17T10:30:05+01:00")
        );
        assert_eq!(
            iso("2026-12-17T10:30:05Z").as_deref(),
            Some("2026-12-17T10:30:05Z")
        );
        assert_eq!(
            iso("2026-12-17T10:30:05+0100").as_deref(),
            Some("2026-12-17T10:30:05+01:00")
        );
        assert_eq!(
            iso("2026-12-17T10:30:05"),
            Some("2026-12-17T10:30:05".to_owned())
        );
    }

    #[test]
    fn invalid_iso_dates() {
        assert_eq!(iso("17/12/2026"), None);
        assert_eq!(iso("2026-13-01"), None);
        assert_eq!(iso("2026-12-17T10"), None);
        assert_eq!(iso("2026-12-17T10:30:05 x"), None);
        assert_eq!(iso("2026-12-17x"), None);
    }

    #[test]
    fn negative_offsets_below_an_hour() {
        let date = PdfDate::parse_pdf("D:20260101000000-00'30'").unwrap();
        assert_eq!(date.utc_offset_minutes, Some(-30));
        assert_eq!(date.to_string(), "2026-01-01T00:00:00-00:30");
    }

    proptest! {
        #[test]
        fn arbitrary_text_never_panics(text in "\\PC{0,30}") {
            let _ = PdfDate::parse_pdf(&text);
            let _ = PdfDate::parse_iso8601(&text);
        }

        #[test]
        fn pdf_dates_round_trip_through_iso(
            year in 0u16..10000, month in 1u8..=12, day in 1u8..=31,
            hour in 0u8..24, minute in 0u8..60, second in 0u8..60,
            offset in prop::option::of(-(23 * 60 + 59)..=23i16 * 60 + 59),
        ) {
            let date = PdfDate { year, month, day, hour, minute, second, utc_offset_minutes: offset };
            prop_assert_eq!(PdfDate::parse_iso8601(&date.to_string()), Some(date));
        }
    }
}
