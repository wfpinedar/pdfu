//! Hilos de renderizado con una cola que se sustituye entera.
//!
//! Un visor pide tiles sin parar mientras el usuario se desplaza o cambia el
//! zoom: lo que pidió hace un momento puede no hacer falta ya. El motor no
//! sabe interrumpir una página a medias (ADR 0010), así que la cancelación
//! se hace en la cola: [`RenderPool::submit`] **sustituye** los trabajos
//! pendientes por la lista nueva, en orden de prioridad. Los que ya están en
//! marcha terminan y entregan su resultado (el que pidió decide si aún le
//! sirve), y no se repiten aunque la lista nueva los incluya.

use std::collections::{HashSet, VecDeque};
use std::hash::Hash;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use pdfu_document::Document;

use crate::hayro_renderer::panic_message;
use crate::{PageRenderer, Pixmap, RenderError, RenderRequest};

/// Un trabajo: qué dibujar y con qué clave identificar el resultado.
#[derive(Debug, Clone)]
pub struct RenderJob<K> {
    /// Clave con la que se entrega el resultado.
    pub key: K,
    /// Documento (compartido, barato de clonar).
    pub document: Document,
    /// Página, escala y región.
    pub request: RenderRequest,
}

/// Función que recibe cada resultado, desde el hilo que lo dibujó.
type Deliver<K> = dyn Fn(K, Result<Pixmap, RenderError>) + Send + Sync;

struct Queue<K> {
    pending: VecDeque<RenderJob<K>>,
    running: HashSet<K>,
    shutdown: bool,
}

struct Shared<K> {
    queue: Mutex<Queue<K>>,
    wake: Condvar,
    renderer: Arc<dyn PageRenderer>,
    deliver: Box<Deliver<K>>,
}

impl<K> Shared<K> {
    fn lock(&self) -> MutexGuard<'_, Queue<K>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Hilos que dibujan trabajos con un [`PageRenderer`].
pub struct RenderPool<K> {
    shared: Arc<Shared<K>>,
    workers: Vec<JoinHandle<()>>,
}

impl<K> std::fmt::Debug for RenderPool<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let queue = self.shared.lock();
        f.debug_struct("RenderPool")
            .field("threads", &self.workers.len())
            .field("pending", &queue.pending.len())
            .field("running", &queue.running.len())
            .finish()
    }
}

impl<K> RenderPool<K>
where
    K: Eq + Hash + Clone + Send + 'static,
{
    /// Arranca `threads` hilos (al menos uno) que dibujan con `renderer` y
    /// entregan cada resultado a `deliver`, desde el propio hilo.
    ///
    /// # Panics
    ///
    /// Si el sistema no puede crear los hilos.
    pub fn new(
        threads: usize,
        renderer: Arc<dyn PageRenderer>,
        deliver: impl Fn(K, Result<Pixmap, RenderError>) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                pending: VecDeque::new(),
                running: HashSet::new(),
                shutdown: false,
            }),
            wake: Condvar::new(),
            renderer,
            deliver: Box::new(deliver),
        });
        let workers = (0..threads.max(1))
            .map(|index| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("pdfu-render-{index}"))
                    .spawn(move || work(&shared))
                    .unwrap_or_else(|error| panic!("cannot start a render thread: {error}"))
            })
            .collect();
        Self { shared, workers }
    }

    /// Sustituye los trabajos pendientes por `jobs`, en orden de prioridad
    /// (el primero, antes). Una lista vacía cancela todo lo pendiente.
    pub fn submit(&self, jobs: Vec<RenderJob<K>>) {
        let mut queue = self.shared.lock();
        queue.pending = jobs.into();
        drop(queue);
        self.shared.wake.notify_all();
    }

    /// Trabajos que esperan turno.
    pub fn pending(&self) -> usize {
        self.shared.lock().pending.len()
    }

    /// Trabajos en marcha.
    pub fn running(&self) -> usize {
        self.shared.lock().running.len()
    }
}

impl<K> Drop for RenderPool<K> {
    fn drop(&mut self) {
        {
            let mut queue = self.shared.lock();
            queue.shutdown = true;
            queue.pending.clear();
        }
        self.shared.wake.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn work<K: Eq + Hash + Clone>(shared: &Shared<K>) {
    loop {
        let job = {
            let mut queue = shared.lock();
            loop {
                if queue.shutdown {
                    return;
                }
                match queue.pending.pop_front() {
                    // Ya lo está dibujando otro hilo: su resultado llegará.
                    Some(job) if queue.running.contains(&job.key) => {}
                    Some(job) => {
                        queue.running.insert(job.key.clone());
                        break job;
                    }
                    None => {
                        queue = shared
                            .wake
                            .wait(queue)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                }
            }
        };
        let key = job.key.clone();
        // Un pánico no debe dejar el hilo muerto ni la clave marcada como en
        // marcha. Si es del motor, se entrega como error: quien pidió el
        // trabajo espera una respuesta.
        let result = catch_unwind(AssertUnwindSafe(|| {
            shared.renderer.render(&job.document, &job.request)
        }))
        .unwrap_or_else(|panic| {
            Err(RenderError::Engine(format!(
                "renderer panicked: {}",
                panic_message(panic.as_ref())
            )))
        });
        let _ = catch_unwind(AssertUnwindSafe(|| (shared.deliver)(job.key, result)));
        let mut queue = shared.lock();
        queue.running.remove(&key);
        // Lo que se pidió otra vez mientras se dibujaba ya está entregado.
        queue.pending.retain(|pending| pending.key != key);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::PageIndex;

    /// Renderizador de prueba: espera a que lo suelten y devuelve un píxel.
    struct Gate {
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl PageRenderer for Gate {
        fn render(&self, _: &Document, _: &RenderRequest) -> Result<Pixmap, RenderError> {
            let _ = self
                .release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5));
            Pixmap::filled(1, 1, [255; 4])
        }
    }

    fn document() -> Document {
        Document::from_bytes(include_bytes!("../../../tests/fixtures/minimal.pdf").as_slice())
            .unwrap()
    }

    fn job(key: u32, document: &Document) -> RenderJob<u32> {
        RenderJob {
            key,
            document: document.clone(),
            request: RenderRequest::new(PageIndex(0), 1.0),
        }
    }

    #[test]
    fn submitting_replaces_pending_work() {
        let (release, gate) = mpsc::channel();
        let (sender, results) = mpsc::channel();
        let pool = RenderPool::new(
            1,
            Arc::new(Gate {
                release: Mutex::new(gate),
            }),
            move |key, result: Result<Pixmap, RenderError>| {
                sender.send((key, result.is_ok())).unwrap();
            },
        );
        let document = document();
        pool.submit(vec![
            job(1, &document),
            job(2, &document),
            job(3, &document),
        ]);
        // Espera a que el hilo tome el 1.
        while pool.running() == 0 {
            std::thread::yield_now();
        }
        // El 2 y el 3 ya no hacen falta; el 1 se repite, pero está en marcha.
        pool.submit(vec![job(1, &document), job(4, &document)]);
        release.send(()).unwrap();
        release.send(()).unwrap();
        let done: Vec<u32> = (0..2)
            .map(|_| results.recv_timeout(Duration::from_secs(5)).unwrap().0)
            .collect();
        assert_eq!(done, [1, 4]);
        assert!(results.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(pool.pending(), 0);
    }

    #[test]
    fn panics_do_not_kill_the_workers() {
        struct Panics;
        impl PageRenderer for Panics {
            fn render(&self, _: &Document, request: &RenderRequest) -> Result<Pixmap, RenderError> {
                assert!(request.scale > 1.0, "boom");
                Pixmap::filled(1, 1, [0; 4])
            }
        }
        let (sender, results) = mpsc::channel();
        let pool = RenderPool::new(1, Arc::new(Panics), move |key, result| {
            sender.send((key, result)).unwrap();
            assert!(key != 3, "the receiver panics too");
        });
        let document = document();
        let mut bad = job(1, &document);
        bad.request.scale = 1.0;
        let mut good = job(2, &document);
        good.request.scale = 2.0;
        let mut bad_receiver = job(3, &document);
        bad_receiver.request.scale = 2.0;
        let mut last = job(4, &document);
        last.request.scale = 2.0;
        pool.submit(vec![bad, good, bad_receiver, last]);

        let wait = || results.recv_timeout(Duration::from_secs(5)).unwrap();
        // El pánico del motor llega como error.
        let (key, result) = wait();
        assert_eq!(key, 1);
        assert!(
            matches!(&result, Err(RenderError::Engine(message)) if message.contains("boom")),
            "{result:?}"
        );
        assert_eq!(wait().0, 2);
        assert_eq!(wait().0, 3);
        assert_eq!(wait().0, 4);
        assert_eq!(pool.running(), 0);
    }

    #[test]
    fn dropping_the_pool_stops_the_threads() {
        let (release, gate) = mpsc::channel();
        let pool = RenderPool::new(
            2,
            Arc::new(Gate {
                release: Mutex::new(gate),
            }),
            |_: u32, _| {},
        );
        let document = document();
        pool.submit((0..10).map(|key| job(key, &document)).collect());
        drop(release);
        drop(pool); // No se queda esperando los 8 pendientes.
    }
}
