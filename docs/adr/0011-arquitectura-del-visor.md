# ADR 0011: Visor con núcleo puro, tiles y un pool de cola sustituible

- **Estado:** aceptado
- **Fecha:** 2026-12-22

## Contexto

M4 lleva las páginas a la GUI. El visor tiene que:

- desplazarse con fluidez por documentos de miles de páginas, a cualquier
  zoom (hasta 3200 %) y en pantallas HiDPI;
- dibujar las páginas fuera del hilo de la interfaz;
- no esperar a trabajo que ya no hace falta. hayro no se puede interrumpir a
  mitad de una página, y algunas tardan segundos ([ADR 0010](0010-renderizado-con-hayro.md)).

Además, la regla 3 de la arquitectura obliga a que la lógica sea una
función pura (`AppState::update(Action) -> Effect`), que se prueba sin
ventana.

## Decisión

1. **El núcleo decide y el shell ejecuta.** El módulo `pdfu_app::viewer` no
   tiene hilos ni iced. Calcula:
   - la maquetación continua: posición de cada página en píxeles lógicos,
     con el tamaño redondeado por `page_pixel_size`, el mismo que usa el
     motor;
   - el zoom (ajustar al ancho, a la página o un porcentaje);
   - qué tiles hacen falta y en qué orden;
   - dónde se dibuja cada tile que llega.

   Pide trabajo con `Effect::Render` y `Effect::ScrollTo`, y recibe los
   resultados como `Action::TileRendered`.
2. **Unidades.** La maquetación y el desplazamiento van en píxeles lógicos
   de la interfaz. Los tiles van en píxeles físicos: 512² a la escala
   `zoom × 96/72 × escala de pantalla`. El 100 % es el tamaño real en un
   monitor de 96 ppp, y con HiDPI se dibuja a la resolución nativa. Las
   posiciones se redondean a la rejilla física para que los tiles casen sin
   costuras.
3. **Tiles con prioridad.** Primero los visibles, del centro de la vista
   hacia fuera. Después, la precarga: media pantalla por arriba, una por
   abajo y algo a los lados. Se piden a lo sumo 96 a la vez (más, si los
   visibles no caben), y al terminar esa tanda se pide el resto. Las páginas
   que el motor no puede dibujar se marcan una vez, muestran la causa y no
   se vuelven a pedir.
4. **Cancelación en la cola.** `pdfu_render::pool::RenderPool` es un grupo
   de hilos con una cola que **se sustituye entera** en cada `submit`, en
   orden de prioridad. Lo que ya está en marcha termina y entrega su
   resultado, y no se repite aunque la lista nueva lo incluya. Un pánico del
   motor se entrega como `RenderError::Engine`, porque quien pidió el trabajo
   espera una respuesta. El núcleo solo pide una lista nueva cuando cambia.
5. **Caché LRU en el núcleo.** Guarda hasta 256 MiB de píxeles
   (`Arc<Pixmap>`). En cada cambio de vista se marcan como usados los tiles
   visibles. Al cambiar el zoom, los tiles de la escala anterior se dibujan
   debajo, escalados, hasta que llegan los nuevos.
6. **La GUI solo traduce.**
   - Un `scrollable` contiene un `stack` del tamaño de toda la maquetación,
     con widgets solo para las páginas cercanas a la vista.
   - Un `sensor` informa del tamaño.
   - Los resultados del pool llegan por un canal que lee una suscripción, en
     lotes.
   - Cada tile tiene un `image::Handle`, que se crea una vez sin copiar los
     píxeles (`Bytes::from_owner`). Así iced reutiliza la textura; se suelta
     cuando el núcleo desaloja el tile.

## Alternativas consideradas

- **Renderizar páginas enteras en vez de tiles.** Es más sencillo, pero a
  zoom alto una página no cabe en un pixmap (`MAX_DIMENSION`) ni en memoria,
  y cada cambio de zoom obliga a redibujarla entera.
- **Cancelar con un token dentro del motor.** hayro no lo admite. Habría que
  modificar el motor o abandonar hilos a medias. Descartar en la cola cubre
  el caso habitual (el usuario se desplaza y lo pendiente deja de importar).
- **La lógica de tiles en la GUI.** No se podría probar sin ventana y
  ataría el visor a iced. En `pdfu-app` las pruebas recorren el flujo
  completo con el pool y el motor reales (`crates/pdfu-app/tests/viewer_pool.rs`).
- **Un `canvas` de iced que dibuje las imágenes.** Da más control, pero
  obliga a reimplementar el desplazamiento y las barras. El `scrollable` con
  widgets posicionados (`pin`) basta con unas decenas de tiles en pantalla.

## Consecuencias

- El visor se prueba sin ventana: maquetación, zoom anclado al centro,
  navegación por número o etiqueta, prioridades y caché.
- El trabajo en marcha no se puede parar: una página que tarda segundos
  ocupa su hilo hasta terminar. El pool usa todos los núcleos menos uno
  (entre 1 y 8) para que eso no bloquee el resto.
- La caché de iced (texturas) sigue a la del núcleo: la memoria total es
  aproximadamente el presupuesto de la caché más las texturas en la GPU.
- Pendiente para la entrega 2 de M4:
  - medir los objetivos (primera página en < 200 ms, 60 fps con 1000
    páginas);
  - miniaturas y marcadores;
  - rotación de la vista y archivos recientes.
