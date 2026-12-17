//! Aplicación de escritorio de pdfu.
//!
//! Es el *shell* imperativo: traduce eventos de iced a [`Action`]s, ejecuta
//! los [`Effect`]s que devuelve [`AppState::update`] y dibuja el estado.
//! No contiene lógica de negocio; esa vive (y se prueba) en `pdfu-app`.

use std::path::PathBuf;

use iced::widget::{button, column, container, operation, row, text, text_input};
use iced::{Element, Length, Task};
use pdfu_app::{Action, AppState, DocumentState, Effect, Password};

/// Campo de la contraseña, para darle el foco al pedirla.
const PASSWORD_INPUT: &str = "password";

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    iced::application(Gui::default, Gui::update, Gui::view)
        .title(Gui::title)
        .window_size((1024.0, 768.0))
        .run()
}

#[derive(Debug, Default)]
struct Gui {
    state: AppState,
    /// Texto del campo de contraseña: estado de la vista, no de la aplicación.
    password_input: String,
}

#[derive(Debug, Clone)]
enum Message {
    OpenClicked,
    FilePicked(Option<PathBuf>),
    PasswordEdited(String),
    PasswordSubmitted,
    PasswordCancelled,
    App(Action),
}

impl Gui {
    fn title(&self) -> String {
        self.state.window_title()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenClicked => Task::perform(pick_pdf(), Message::FilePicked),
            Message::FilePicked(Some(path)) => self.dispatch(Action::OpenRequested(path)),
            Message::FilePicked(None) => Task::none(),
            Message::PasswordEdited(value) => {
                self.password_input = value;
                Task::none()
            }
            Message::PasswordSubmitted => {
                let password = Password::new(std::mem::take(&mut self.password_input));
                self.dispatch(Action::PasswordSubmitted(password))
            }
            Message::PasswordCancelled => {
                self.password_input.clear();
                self.dispatch(Action::PasswordCancelled)
            }
            Message::App(action) => self.dispatch(action),
        }
    }

    /// Pasa la acción al núcleo y ejecuta el efecto resultante.
    fn dispatch(&mut self, action: Action) -> Task<Message> {
        let task = match self.state.update(action) {
            Effect::None => Task::none(),
            Effect::LoadDocument { path, password } => Task::perform(
                // TODO(M4): mover la E/S a un pool dedicado con cancelación.
                async move { pdfu_app::load_document(path, password.as_ref()) },
                Message::App,
            ),
        };
        if matches!(
            self.state.document(),
            DocumentState::PasswordRequired { .. }
        ) {
            task.chain(operation::focus(PASSWORD_INPUT))
        } else {
            task
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let toolbar = row![button("Abrir PDF…").on_press(Message::OpenClicked)]
            .spacing(8)
            .padding(8);

        let content: Element<'_, Message> = match self.state.document() {
            DocumentState::PasswordRequired { .. } => self.password_prompt(),
            _ => text("El visor de páginas llega en el hito M4.")
                .size(16)
                .into(),
        };
        let viewer = container(content).center(Length::Fill);

        let status_bar = container(text(self.state.status_line()).size(14)).padding(8);

        column![toolbar, viewer, status_bar].into()
    }

    /// Petición de la contraseña de un documento cifrado.
    fn password_prompt(&self) -> Element<'_, Message> {
        let input = text_input("Contraseña", &self.password_input)
            .id(PASSWORD_INPUT)
            .secure(true)
            .on_input(Message::PasswordEdited)
            .on_submit(Message::PasswordSubmitted)
            .width(Length::Fixed(320.0));
        let buttons = row![
            button("Cancelar").on_press(Message::PasswordCancelled),
            button("Abrir").on_press(Message::PasswordSubmitted),
        ]
        .spacing(8);
        column![
            text("Este documento está protegido con contraseña.").size(16),
            input,
            buttons
        ]
        .spacing(12)
        .into()
    }
}

async fn pick_pdf() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title("Abrir PDF")
        .add_filter("PDF", &["pdf"])
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}
