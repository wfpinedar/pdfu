//! Atajos de teclado: una función pura de tecla a acción, para poder
//! probarla sin ventana.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use pdfu_app::Action;
use pdfu_app::viewer::{Navigation, Zoom};

/// Lo que hace un atajo.
#[derive(Debug, Clone)]
pub(crate) enum Shortcut {
    /// Abrir un archivo (diálogo).
    Open,
    /// Una acción del núcleo.
    App(Action),
}

/// Atajo de la tecla `key` (lógica, sin Ctrl aplicado) con `modifiers`.
/// Las convenciones son las de los visores habituales: Ctrl + y Ctrl −
/// para el zoom; Ctrl 0, 1 y 2 para página completa, tamaño real y ancho.
pub(crate) fn shortcut(key: &Key, modifiers: Modifiers) -> Option<Shortcut> {
    let app = |action| Some(Shortcut::App(action));
    match key.as_ref() {
        Key::Character(character) if modifiers.command() => match character {
            "o" | "O" => Some(Shortcut::Open),
            "+" | "=" => app(Action::ZoomIn),
            "-" => app(Action::ZoomOut),
            "0" => app(Action::SetZoom(Zoom::FitPage)),
            "1" => app(Action::SetZoom(Zoom::Factor(1.0))),
            "2" => app(Action::SetZoom(Zoom::FitWidth)),
            _ => None,
        },
        Key::Named(Named::Home) => app(Action::Navigate(Navigation::First)),
        Key::Named(Named::End) => app(Action::Navigate(Navigation::Last)),
        Key::Named(Named::PageUp) => app(Action::Navigate(Navigation::Previous)),
        Key::Named(Named::PageDown) => app(Action::Navigate(Navigation::Next)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(text: &str) -> Key {
        Key::Character(text.into())
    }

    fn action(shortcut: Option<&Shortcut>) -> String {
        format!("{shortcut:?}")
    }

    #[test]
    fn zoom_and_open_need_the_command_key() {
        let ctrl = Modifiers::COMMAND;
        assert!(matches!(
            shortcut(&character("o"), ctrl),
            Some(Shortcut::Open)
        ));
        assert!(shortcut(&character("o"), Modifiers::empty()).is_none());
        assert_eq!(
            action(shortcut(&character("="), ctrl).as_ref()),
            action(Some(&Shortcut::App(Action::ZoomIn)))
        );
        assert_eq!(
            action(shortcut(&character("+"), ctrl | Modifiers::SHIFT).as_ref()),
            action(Some(&Shortcut::App(Action::ZoomIn)))
        );
        assert_eq!(
            action(shortcut(&character("2"), ctrl).as_ref()),
            action(Some(&Shortcut::App(Action::SetZoom(Zoom::FitWidth))))
        );
        assert!(shortcut(&character("x"), ctrl).is_none());
    }

    #[test]
    fn page_keys_navigate() {
        assert_eq!(
            action(shortcut(&Key::Named(Named::End), Modifiers::empty()).as_ref()),
            action(Some(&Shortcut::App(Action::Navigate(Navigation::Last))))
        );
        assert_eq!(
            action(shortcut(&Key::Named(Named::PageDown), Modifiers::COMMAND).as_ref()),
            action(Some(&Shortcut::App(Action::Navigate(Navigation::Next))))
        );
        assert!(shortcut(&Key::Named(Named::Tab), Modifiers::empty()).is_none());
    }
}
