//! Aplicación de escritorio de pdfu.
//!
//! Es el *shell* imperativo: traduce eventos de iced a [`Action`]s, ejecuta
//! los [`Effect`]s que devuelve [`AppState::update`] y dibuja el estado.
//! No contiene lógica de negocio; esa vive (y se prueba) en `pdfu-app`.
//!
//! Los tiles se dibujan en un [`RenderPool`]; sus resultados vuelven a iced
//! por un canal que lee una suscripción. Ver el ADR 0011.

mod canvas;
mod shortcuts;

use std::path::PathBuf;
use std::sync::Arc;

use iced::futures::channel::{mpsc, oneshot};
use iced::futures::{SinkExt, StreamExt};
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::{button, column, container, row, text, text_input};
use iced::{Alignment, Element, Event, Length, Subscription, Task, event, keyboard, window};
use pdfu_app::viewer::{TileKey, Zoom};
use pdfu_app::{Action, AppState, DocumentState, Effect, Password, RenderTiles};
use pdfu_render::pool::RenderPool;
use pdfu_render::{HayroRenderer, Pixmap, RenderError};

use canvas::TileImages;
use shortcuts::Shortcut;

/// Campo de la contraseña, para darle el foco al pedirla.
const PASSWORD_INPUT: &str = "password";

/// Un tile dibujado, tal como sale del pool.
type Delivery = (TileKey, Result<Pixmap, RenderError>);

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    iced::application(Gui::new, Gui::update, Gui::view)
        .title(Gui::title)
        .subscription(Gui::subscription)
        .window_size((1024.0, 768.0))
        .run()
}

#[derive(Debug, Default)]
struct Gui {
    state: AppState,
    /// Texto del campo de contraseña: estado de la vista, no de la aplicación.
    password_input: String,
    /// Texto del campo «ir a la página».
    page_input: String,
    /// Hilos de renderizado; se crean cuando la suscripción da el canal de
    /// vuelta.
    pool: Option<RenderPool<TileKey>>,
    /// Última petición hecha antes de que existiera el pool.
    queued: Option<RenderTiles>,
    /// Imágenes de los tiles para iced.
    images: TileImages,
}

#[derive(Debug, Clone)]
enum Message {
    OpenClicked,
    FilePicked(Option<PathBuf>),
    PasswordEdited(String),
    PasswordSubmitted,
    PasswordCancelled,
    PageEdited(String),
    PageSubmitted,
    /// La suscripción de resultados está lista: con este canal le llegan.
    RendererReady(mpsc::UnboundedSender<Delivery>),
    /// Tiles que llegaron juntos.
    Tiles(Vec<Delivery>),
    /// La carga en segundo plano terminó sin respuesta (pánico del hilo).
    LoadLost,
    App(Action),
}

impl Gui {
    fn new() -> (Self, Task<Message>) {
        let mut gui = Self::default();
        let scale_factor = window::oldest()
            .and_then(window::scale_factor)
            .map(|scale_factor| Message::App(Action::ScaleFactorChanged(scale_factor)));
        // `pdfu-gui archivo.pdf` abre el archivo al arrancar.
        let open = match std::env::args_os().nth(1) {
            Some(path) => gui.dispatch(Action::OpenRequested(PathBuf::from(path))),
            None => Task::none(),
        };
        (gui, Task::batch([scale_factor, open]))
    }

    fn title(&self) -> String {
        self.state.window_title()
    }

    fn subscription(_: &Self) -> Subscription<Message> {
        Subscription::batch([
            event::listen_with(on_event),
            Subscription::run(render_results),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenClicked => Task::perform(pick_pdf(), Message::FilePicked),
            Message::FilePicked(Some(path)) => self.dispatch(Action::OpenRequested(path)),
            Message::FilePicked(None) | Message::LoadLost => Task::none(),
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
            Message::PageEdited(value) => {
                self.page_input = value;
                Task::none()
            }
            Message::PageSubmitted => {
                let page = std::mem::take(&mut self.page_input);
                self.dispatch(Action::GoToPage(page))
            }
            Message::RendererReady(sender) => {
                let pool = RenderPool::new(
                    render_threads(),
                    Arc::new(HayroRenderer::new()),
                    move |key, result| {
                        // Si la interfaz ya cerró, el resultado no le importa a nadie.
                        let _ = sender.unbounded_send((key, result));
                    },
                );
                if let Some(tiles) = self.queued.take() {
                    pool.submit(tiles.jobs());
                }
                self.pool = Some(pool);
                Task::none()
            }
            Message::Tiles(deliveries) => {
                let tasks: Vec<Task<Message>> = deliveries
                    .into_iter()
                    .map(|(key, result)| {
                        self.dispatch(Action::TileRendered {
                            key,
                            result: result.map(Arc::new),
                        })
                    })
                    .collect();
                Task::batch(tasks)
            }
            Message::App(action) => self.dispatch(action),
        }
    }

    /// Pasa la acción al núcleo y ejecuta los efectos resultantes.
    fn dispatch(&mut self, action: Action) -> Task<Message> {
        let tasks: Vec<Task<Message>> = self
            .state
            .update(action)
            .into_vec()
            .into_iter()
            .map(|effect| self.run(effect))
            .collect();
        self.images.sync(self.state.viewer());
        let task = Task::batch(tasks);
        if matches!(
            self.state.document(),
            DocumentState::PasswordRequired { .. }
        ) {
            task.chain(operation::focus(PASSWORD_INPUT))
        } else {
            task
        }
    }

    fn run(&mut self, effect: Effect) -> Task<Message> {
        match effect {
            Effect::None | Effect::Batch(_) => Task::none(),
            Effect::LoadDocument { path, password } => load_in_background(path, password),
            Effect::Render(tiles) => {
                match &self.pool {
                    Some(pool) => pool.submit(tiles.jobs()),
                    None => self.queued = Some(tiles),
                }
                Task::none()
            }
            Effect::CancelRendering => {
                if let Some(pool) = &self.pool {
                    pool.submit(Vec::new());
                }
                self.queued = None;
                Task::none()
            }
            Effect::ScrollTo { x, y } => operation::scroll_to(
                canvas::VIEWER,
                AbsoluteOffset {
                    x: Some(x),
                    y: Some(y),
                },
            ),
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = match (self.state.document(), self.state.viewer()) {
            (DocumentState::PasswordRequired { .. }, _) => container(self.password_prompt())
                .center(Length::Fill)
                .into(),
            (DocumentState::Loaded(_), Some(viewer)) => canvas::document(
                viewer,
                &self.images,
                |viewport| {
                    let offset = viewport.absolute_offset();
                    Message::App(Action::Scrolled {
                        x: offset.x,
                        y: offset.y,
                    })
                },
                |size| {
                    Message::App(Action::Resized {
                        width: size.width,
                        height: size.height,
                    })
                },
            ),
            _ => container(
                text("Abre un PDF con el botón, con Ctrl+O o arrastrándolo aquí.").size(16),
            )
            .center(Length::Fill)
            .into(),
        };

        let status_bar = container(text(self.state.status_line()).size(14)).padding(8);

        column![self.toolbar(), content, status_bar].into()
    }

    fn toolbar(&self) -> Element<'_, Message> {
        let open = button("Abrir PDF…").on_press(Message::OpenClicked);
        let Some(viewer) = self.state.viewer() else {
            return row![open].spacing(8).padding(8).into();
        };
        let app = Message::App;
        let percent = format!("{:.0} %", viewer.layout().factor() * 100.0);
        let zoom = row![
            button("−").on_press(app(Action::ZoomOut)),
            text(percent).width(Length::Fixed(64.0)).center(),
            button("+").on_press(app(Action::ZoomIn)),
            button("Ancho").on_press(app(Action::SetZoom(Zoom::FitWidth))),
            button("Página").on_press(app(Action::SetZoom(Zoom::FitPage))),
            button("100 %").on_press(app(Action::SetZoom(Zoom::Factor(1.0)))),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        let page = row![
            text_input("Página", &self.page_input)
                .on_input(Message::PageEdited)
                .on_submit(Message::PageSubmitted)
                .width(Length::Fixed(80.0)),
            text(viewer.page_indicator()),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        row![open, zoom, page]
            .spacing(24)
            .padding(8)
            .align_y(Alignment::Center)
            .into()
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

/// Eventos de la ventana y del teclado que interesan a la aplicación.
fn on_event(event: Event, status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::FileDropped(path)) => {
            Some(Message::App(Action::OpenRequested(path)))
        }
        Event::Window(window::Event::Rescaled(scale_factor)) => {
            Some(Message::App(Action::ScaleFactorChanged(scale_factor)))
        }
        // Las teclas que ya usó un widget (p. ej., un campo de texto) no son atajos.
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
            if status == event::Status::Ignored =>
        {
            shortcuts::shortcut(&key, modifiers).map(|shortcut| match shortcut {
                Shortcut::Open => Message::OpenClicked,
                Shortcut::App(action) => Message::App(action),
            })
        }
        _ => None,
    }
}

/// Suscripción que crea el canal de resultados del pool, lo entrega con
/// [`Message::RendererReady`] y reenvía lo que llegue, en lotes.
fn render_results() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(16, async |mut output| {
        let (sender, receiver) = mpsc::unbounded();
        if output.send(Message::RendererReady(sender)).await.is_err() {
            return;
        }
        let mut batches = receiver.ready_chunks(64);
        while let Some(batch) = batches.next().await {
            if output.send(Message::Tiles(batch)).await.is_err() {
                return;
            }
        }
    })
}

/// Lee el documento en un hilo propio: la E/S y el análisis no bloquean ni
/// la interfaz ni los hilos del ejecutor de iced.
fn load_in_background(path: PathBuf, password: Option<Password>) -> Task<Message> {
    let (sender, receiver) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(pdfu_app::load_document(path, password.as_ref()));
    });
    Task::perform(receiver, |result| {
        result.map_or_else(
            |oneshot::Canceled| {
                tracing::error!("document loading thread ended without an answer");
                Message::LoadLost
            },
            Message::App,
        )
    })
}

/// Hilos de renderizado: todos los núcleos menos uno (para la interfaz),
/// entre 1 y 8.
fn render_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(2, std::num::NonZeroUsize::get)
        .saturating_sub(1)
        .clamp(1, 8)
}

async fn pick_pdf() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title("Abrir PDF")
        .add_filter("PDF", &["pdf"])
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}
