//! macOS: abrir documentos y enlaces que manda el sistema por Apple Events (doble clic en un `.md`
//! en Finder, «Abrir con», arrastrar al Dock, enlaces `iureditor://`). En macOS no llegan como
//! argumentos y winit no los atiende: se registran manejadores en `NSAppleEventManager` al avisar
//! `NSApplicationWillFinishLaunching` (después AppKit ya puso los suyos y antes de entregar los del
//! arranque) y lo recibido se encola para la ventana, como lo que manda un segundo `iureditor`.

use std::sync::{Mutex, OnceLock};

/// Lo recibido y aún no atendido (rutas `file://` y enlaces `iureditor://`).
static QUEUE: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Para despertar a la ventana al recibir algo.
static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Como mucho, lo que se encola.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAX_QUEUE: usize = 64;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn push(items: Vec<String>) {
    if items.is_empty() {
        return;
    }
    if let Ok(mut q) = QUEUE.lock() {
        for i in items {
            if q.len() < MAX_QUEUE {
                q.push(i);
            }
        }
    }
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

/// Lo recibido desde la última vez.
pub(crate) fn take() -> Vec<String> {
    QUEUE.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// La ventana ya existe: que la despierten.
pub(crate) fn set_ctx(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

#[cfg(target_os = "macos")]
pub(crate) use imp::install;

/// En los demás sistemas no hay nada que instalar.
#[cfg(not(target_os = "macos"))]
pub(crate) fn install() {}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod imp {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{ClassType, class, define_class, msg_send, sel};

    /// Códigos de cuatro letras de los Apple Events.
    const fn four(c: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*c)
    }
    const K_CORE_EVENT_CLASS: u32 = four(b"aevt");
    const K_AE_OPEN_DOCUMENTS: u32 = four(b"odoc");
    const K_INTERNET_EVENT_CLASS: u32 = four(b"GURL");
    const K_AE_GET_URL: u32 = four(b"GURL");
    const KEY_DIRECT_OBJECT: u32 = four(b"----");
    const TYPE_FILE_URL: u32 = four(b"furl");

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "IureEditorAppleEvents"]
        struct Handler;

        impl Handler {
            #[unsafe(method(appWillFinish:))]
            fn app_will_finish(&self, _note: &AnyObject) {
                // SAFETY: mensajes de Foundation con sus tipos (selectores y códigos de 32 bits).
                unsafe {
                    let mgr: *mut AnyObject = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
                    if mgr.is_null() {
                        return;
                    }
                    for (class, id) in [(K_CORE_EVENT_CLASS, K_AE_OPEN_DOCUMENTS), (K_INTERNET_EVENT_CLASS, K_AE_GET_URL)] {
                        let _: () = msg_send![
                            mgr,
                            setEventHandler: self,
                            andSelector: sel!(handleEvent:withReplyEvent:),
                            forEventClass: class,
                            andEventID: id
                        ];
                    }
                }
            }

            #[unsafe(method(handleEvent:withReplyEvent:))]
            fn handle_event(&self, event: &AnyObject, _reply: &AnyObject) {
                super::push(items(event));
            }
        }
    );

    /// El texto de un `NSString` (vacío si es nulo).
    unsafe fn string(s: *mut AnyObject) -> String {
        if s.is_null() {
            return String::new();
        }
        // SAFETY: `s` es un NSString vivo; `UTF8String` vive mientras él.
        unsafe {
            let p: *const std::ffi::c_char = msg_send![s, UTF8String];
            if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
        }
    }

    /// El texto de un descriptor: una URL de archivo (`furl`) o un texto.
    unsafe fn text_of(desc: *mut AnyObject) -> Option<String> {
        if desc.is_null() {
            return None;
        }
        // SAFETY: descriptores de un Apple Event vivo; `data` es la URL en UTF-8.
        unsafe {
            let furl: *mut AnyObject = msg_send![desc, coerceToDescriptorType: TYPE_FILE_URL];
            if !furl.is_null() {
                let data: *mut AnyObject = msg_send![furl, data];
                if !data.is_null() {
                    let len: usize = msg_send![data, length];
                    let bytes: *const u8 = msg_send![data, bytes];
                    if !bytes.is_null() && len > 0 && len < 64 * 1024 {
                        let s = std::slice::from_raw_parts(bytes, len);
                        return Some(String::from_utf8_lossy(s).trim_end_matches('\0').to_string());
                    }
                }
            }
            let s = string(msg_send![desc, stringValue]);
            (!s.is_empty()).then_some(s)
        }
    }

    /// Las rutas o enlaces de un Apple Event (`odoc`: una lista de archivos; `GURL`: un enlace).
    fn items(event: &AnyObject) -> Vec<String> {
        // SAFETY: el evento vive durante el manejador; los mensajes son de NSAppleEventDescriptor.
        unsafe {
            let direct: *mut AnyObject = msg_send![event, paramDescriptorForKeyword: KEY_DIRECT_OBJECT];
            if direct.is_null() {
                return Vec::new();
            }
            let class: u32 = msg_send![event, eventClass];
            if class == K_INTERNET_EVENT_CLASS {
                return text_of(direct).into_iter().collect();
            }
            let n: isize = msg_send![direct, numberOfItems];
            if n <= 0 {
                return text_of(direct).into_iter().collect();
            }
            (1..=n.min(64))
                .filter_map(|i| {
                    let item: *mut AnyObject = msg_send![direct, descriptorAtIndex: i];
                    text_of(item)
                })
                .collect()
        }
    }

    /// Antes de crear la ventana: esperar `NSApplicationWillFinishLaunching` para registrarse.
    pub(crate) fn install() {
        // SAFETY: el observador vive para siempre (se suelta a propósito); mensajes de Foundation.
        unsafe {
            let h: Retained<Handler> = msg_send![Handler::class(), new];
            let name: *mut AnyObject = msg_send![class!(NSString), alloc];
            let name: *mut AnyObject = msg_send![
                name,
                initWithUTF8String: c"NSApplicationWillFinishLaunchingNotification".as_ptr()
            ];
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            if center.is_null() || name.is_null() {
                return;
            }
            let _: () = msg_send![
                center,
                addObserver: &*h,
                selector: sel!(appWillFinish:),
                name: name,
                object: std::ptr::null_mut::<AnyObject>()
            ];
            std::mem::forget(h);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn queues_until_taken() {
        super::push(vec!["file:///tmp/a.md".into(), "iureditor://open?path=%2Ftmp%2Fb.md".into()]);
        super::push((0..100).map(|i| format!("/tmp/{i}.md")).collect());
        let got = super::take();
        assert_eq!(got.len(), super::MAX_QUEUE);
        assert_eq!(got.first().map(String::as_str), Some("file:///tmp/a.md"));
        assert!(super::take().is_empty());
    }
}
