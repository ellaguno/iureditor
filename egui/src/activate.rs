//! Traer la ventana al frente cuando otro `iureditor` le pasa un archivo (o se abre sin nada).
//!
//! En Wayland una ventana no puede pedir el foco por su cuenta (`ViewportCommand::Focus` no hace
//! nada en winit): hace falta el **token de activación** que el lanzador (GNOME, el gestor de
//! archivos) le da al proceso nuevo en `XDG_ACTIVATION_TOKEN`. El segundo `iureditor` lo manda con
//! sus argumentos y aquí se usa con `xdg_activation_v1.activate` sobre la superficie de la ventana.
//! winit solo sabe aplicar un token al crear la ventana, así que se habla con el compositor por la
//! misma conexión (la de winit, tomada de los manejadores crudos) con una cola de eventos propia.
//!
//! Se hace desde el hilo que escucha a las otras instancias y no al dibujar: una ventana tapada no
//! recibe cuadros en Wayland, así que ni siquiera llegaría a enterarse. Sin token (p. ej. desde una
//! terminal) se pide uno sin foco, que es pedir atención: GNOME avisa «IureEditor está listo».

/// El token que el lanzador le dio a este proceso (Wayland; `DESKTOP_STARTUP_ID` en X11).
pub fn launch_token() -> Option<String> {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].iter().find_map(|k| std::env::var(k).ok()).filter(|t| valid_token(t))
}

/// Acotado y sin caracteres de control (viaja por el socket de la instancia).
pub fn valid_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= 512 && !t.chars().any(char::is_control)
}

/// ¿Piden estos argumentos traer la ventana al frente? Abrir, sí; escribir por voz (`insert`,
/// `edit`) no le quita el foco a nadie.
pub fn wants_front(args: &[String]) -> bool {
    use crate::links::Link;
    args.is_empty() || args.iter().any(|a| matches!(crate::links::parse(a), Some(Link::Open(_) | Link::IureDoc { .. })))
}

/// Quien sabe traer la ventana al frente fuera del dibujo (hoy, solo en Wayland).
pub struct Activator {
    #[cfg(target_os = "linux")]
    wayland: Option<std::sync::Mutex<wayland::Link>>,
}

impl Activator {
    /// Se crea con la ventana (en su hilo). En lo que no es Wayland no hace nada: ahí basta
    /// `ViewportCommand::Focus`.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Activator {
        #[cfg(target_os = "linux")]
        {
            Activator { wayland: wayland::Link::new(cc).map(std::sync::Mutex::new) }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = cc;
            Activator {}
        }
    }

    /// Trae la ventana al frente con el token del lanzador (o pide atención si no lo hay).
    pub fn bring_to_front(&self, token: Option<&str>) {
        #[cfg(target_os = "linux")]
        if let Some(l) = &self.wayland
            && let Ok(mut l) = l.lock()
        {
            l.activate(token.filter(|t| valid_token(t)));
        }
        #[cfg(not(target_os = "linux"))]
        let _ = token;
    }
}

#[cfg(target_os = "linux")]
mod wayland {
    use raw_window_handle::{HasDisplayHandle as _, HasWindowHandle as _, RawDisplayHandle, RawWindowHandle};
    use wayland_client::backend::{Backend, ObjectId};
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
    use wayland_client::{Connection, Dispatch, EventQueue, Proxy as _, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{self, XdgActivationTokenV1};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    /// El token que el compositor da cuando se pide uno propio.
    #[derive(Default)]
    struct State {
        own_token: Option<String>,
    }

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: <WlRegistry as wayland_client::Proxy>::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    wayland_client::delegate_noop!(State: ignore XdgActivationV1);

    impl Dispatch<XdgActivationTokenV1, ()> for State {
        fn event(
            state: &mut Self,
            _: &XdgActivationTokenV1,
            event: xdg_activation_token_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_activation_token_v1::Event::Done { token } = event {
                state.own_token = Some(token);
            }
        }
    }

    /// `xdg_activation_v1` sobre la conexión Wayland de la ventana, con cola de eventos propia.
    pub struct Link {
        conn: Connection,
        queue: EventQueue<State>,
        activation: XdgActivationV1,
        surface: WlSurface,
    }

    impl Link {
        /// `None` si la ventana no es de Wayland o el compositor no tiene el protocolo.
        #[allow(unsafe_code)]
        pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Link> {
            let (display, window) = (cc.display_handle().ok()?, cc.window_handle().ok()?);
            let RawDisplayHandle::Wayland(d) = display.as_raw() else { return None };
            let RawWindowHandle::Wayland(w) = window.as_raw() else { return None };
            // SAFETY: es el `wl_display` vivo de winit (el de esta ventana), que dura lo que la
            // app; `from_foreign_display` no lo cierra y usa una cola de eventos aparte.
            let backend = unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) };
            let conn = Connection::from_backend(backend);
            let (globals, queue) = registry_queue_init::<State>(&conn).ok()?;
            let activation = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
            // SAFETY: es el `wl_surface` vivo de la ventana principal, de esa misma conexión; la
            // ventana dura lo que la app y la escucha que usa esto se detiene al cerrarla.
            let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), w.surface.as_ptr().cast()) }.ok()?;
            let surface = WlSurface::from_id(&conn, id).ok()?;
            Some(Link { conn, queue, activation, surface })
        }

        /// Activa la ventana con el token del lanzador; sin él, con uno pedido aquí (que, sin
        /// venir de una acción del usuario, el compositor atiende marcando la ventana).
        pub fn activate(&mut self, token: Option<&str>) {
            let mut state = State::default();
            let token = match token {
                Some(t) => Some(t.to_owned()),
                None => {
                    let req = self.activation.get_activation_token(&self.queue.handle(), ());
                    req.set_surface(&self.surface);
                    req.commit();
                    // El compositor contesta siempre con `done`; como mucho unas vueltas.
                    for _ in 0..8 {
                        if state.own_token.is_some() || self.queue.blocking_dispatch(&mut state).is_err() {
                            break;
                        }
                    }
                    req.destroy();
                    state.own_token.take()
                }
            };
            if let Some(t) = token {
                self.activation.activate(t, &self.surface);
            }
            // Vacía lo que haya llegado a esta cola (altas y bajas de globales) y envía.
            let _ = self.queue.dispatch_pending(&mut state);
            let _ = self.conn.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_bounded_and_printable() {
        assert!(valid_token("gnome-shell/IureEditor/1234-5-host_TIME678"));
        assert!(!valid_token(""));
        assert!(!valid_token("a\nb"));
        assert!(!valid_token(&"x".repeat(600)));
    }

    #[test]
    fn opening_comes_to_front_but_dictation_does_not() {
        assert!(wants_front(&[]), "abrir iureditor sin nada");
        assert!(wants_front(&["/tmp/a.md".into()]));
        assert!(!wants_front(&["iureditor://insert?text=hola".into()]));
        assert!(wants_front(&["iureditor://insert?text=hola".into(), "/tmp/a.md".into()]));
    }
}
