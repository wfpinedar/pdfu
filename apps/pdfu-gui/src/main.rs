//! Aplicación de escritorio de pdfu.
//!
//! Es el *shell* imperativo: traduce eventos de iced a [`Action`]s, ejecuta
//! los [`Effect`]s que devuelve [`AppState::update`] y dibuja el estado.
//! No contiene lógica de negocio; esa vive (y se prueba) en `pdfu-app`.

use std::path::PathBuf;

use iced::widget::{button, column, container, row, text};
use iced::{Element, Length, Task};
use pdfu_app::{Action, AppState, Effect};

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
}

#[derive(Debug, Clone)]
enum Message {
    OpenClicked,
    FilePicked(Option<PathBuf>),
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
            Message::App(action) => self.dispatch(action),
        }
    }

    /// Pasa la acción al núcleo y ejecuta el efecto resultante.
    fn dispatch(&mut self, action: Action) -> Task<Message> {
        match self.state.update(action) {
            Effect::None => Task::none(),
            Effect::LoadDocument(path) => Task::perform(
                // TODO(M4): mover la E/S a un pool dedicado con cancelación.
                async move { pdfu_app::load_document(path) },
                Message::App,
            ),
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let toolbar = row![button("Abrir PDF…").on_press(Message::OpenClicked)]
            .spacing(8)
            .padding(8);

        let viewer = container(text("El visor de páginas llega en el hito M4.").size(16))
            .center(Length::Fill);

        let status_bar = container(text(self.state.status_line()).size(14)).padding(8);

        column![toolbar, viewer, status_bar].into()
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
