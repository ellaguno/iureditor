//! IureEditor 2.0 (S1.15 de la suite Iurefficient), primera entrega: abrir, escribir y guardar
//! Markdown con el editor de documentos de la suite (`DocEditor` por bloques, el mismo de las notas
//! de IureDesk y de IureProject). Convive con IureEditor Tauri hasta la paridad.
//!
//! Uso: `iureditor [archivo.md…]`; sin ventana, `iureditor --export entrada.md salida.(html|docx|pdf)`
//! o `iureditor --mcp` (servidor MCP por stdio: exportar, convertir, plantillas).

// Sin consola en Windows (MCP por stdio sigue funcionando: el cliente pasa sus tuberías).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod activate;
mod asciipaste;
mod app;
mod assistant;
mod backlinks;
mod chrome;
mod diagrams;
mod dicts;
mod doc;
mod drafts;
mod export;
mod help;
mod images;
mod instance;
mod iure;
mod links;
mod macos;
mod mcp;
mod migrate;
mod navhistory;
mod notes;
mod palette;
mod relink;
mod sidebar;
mod templates;
mod updates;

use std::process::ExitCode;

/// El icono de la ventana (el de la 1.x; en Linux manda el del `.desktop`).
fn window_icon() -> std::sync::Arc<egui::IconData> {
    let png = include_bytes!("../../src-tauri/icons/128x128.png");
    let icon = image::load_from_memory_with_format(png, image::ImageFormat::Png).map(|i| {
        let rgba = i.into_rgba8();
        egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() }
    });
    std::sync::Arc::new(icon.unwrap_or_default())
}

fn main() -> ExitCode {
    iurefficient_ui::lang::set_lang(iurefficient_ui::lang::detect());
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--mcp") {
        return ExitCode::from(u8::try_from(mcp::run_stdio()).unwrap_or(1));
    }
    if args.first().is_some_and(|a| a == "--export") {
        return export_cli(args.get(1), args.get(2));
    }
    let args: Vec<String> = args.into_iter().take(64).map(|a| a.to_string_lossy().into_owned()).collect();
    // ¿Ya hay una ventana? Se le pasan los argumentos (y se trae al frente) y se termina.
    let runtime = instance::runtime_dir();
    if let Some(dir) = &runtime
        && instance::forward(dir, &args, activate::launch_token().as_deref())
    {
        return ExitCode::SUCCESS;
    }
    // Los archivos de la línea de órdenes, uno por pestaña; sin ninguno, la sesión anterior. Los
    // enlaces que escriben (`insert`, `edit`) se aplican ya con la ventana abierta.
    let mut docs = Vec::new();
    let mut notice = None;
    let mut pending = Vec::new();
    for arg in args {
        let Some(links::Link::Open(path)) = links::parse(&arg) else {
            pending.push(arg);
            continue;
        };
        match doc::Doc::open(&path) {
            Ok(d) => docs.push(d),
            // Un archivo nuevo: se crea al guardar.
            Err(doc::DocError::Io(_)) if !path.exists() => {
                docs.push(doc::Doc { path: Some(path), ..Default::default() });
            }
            Err(e) => notice = Some(e.human(&path)),
        }
    }
    // Primer arranque de la 2.0: lo de la 1.x (recientes, sesión, borradores) y el aviso.
    if let Some(m) = migrate::run()
        && notice.is_none()
    {
        notice = Some(migrate::notice(&m));
    }
    let mut active = docs.len().saturating_sub(1);
    if docs.is_empty()
        && let Some(f) = drafts::session_file()
    {
        let (paths, a) = drafts::load_session(&f);
        docs = paths.iter().filter_map(|p| doc::Doc::open(p).ok()).collect();
        active = a;
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("IureEditor")
            .with_app_id("iureditor")
            .with_inner_size([1000.0, 760.0])
            .with_icon(window_icon())
            // Barra de título propia (pestañas, menú ☰, botones de la ventana), como la 1.x; con
            // IUREDITOR_SYSTEM_TITLEBAR=1, la del sistema.
            .with_decorations(system_titlebar()),
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    // macOS: los .md y enlaces que manda Finder llegan por Apple Events, no como argumentos.
    macos::install();
    let result = eframe::run_native(
        "IureEditor",
        options,
        Box::new(move |cc| {
            macos::set_ctx(&cc.egui_ctx);
            let mut app = app::EditorApp::with_docs(docs, active, notice);
            if let Some(f) = drafts::prefs_file() {
                app = app.with_prefs(f);
            }
            app.pending = pending;
            if !system_titlebar() {
                app.chrome = Some(iurefficient_ui::window::WindowChrome::detect());
            }
            // Escucha a las siguientes `iureditor` (abrir, dictar).
            if let Some(dir) = &runtime {
                let (tx, rx) = std::sync::mpsc::channel();
                let ctx = cc.egui_ctx.clone();
                // Al frente desde este hilo: tapada, la ventana no recibe cuadros en Wayland.
                let front = activate::Activator::new(cc);
                match instance::listen(dir, move |(a, token)| {
                    if activate::wants_front(&a) {
                        front.bring_to_front(token.as_deref());
                    }
                    let _ = tx.send(a);
                    ctx.request_repaint();
                }) {
                    // Vive lo que dure la ventana (al cerrarla se borra el punto de acceso).
                    Ok(l) => app.set_incoming(rx, l),
                    Err(e) => eprintln!("IureEditor: {e}"),
                }
            }
            // ¿Quedaron borradores de un cierre inesperado?
            app.recovery = drafts::drafts_dir().map(|d| drafts::orphans(&d)).unwrap_or_default();
            Ok(Box::new(Window(app)))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("IureEditor: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `--export entrada.md salida.html|docx`: exporta sin abrir la ventana.
fn export_cli(input: Option<&std::ffi::OsString>, output: Option<&std::ffi::OsString>) -> ExitCode {
    use iurefficient_ui::lang::pick;
    let (Some(input), Some(output)) = (input, output) else {
        eprintln!("{} iureditor --export entrada.md salida.(html|docx|pdf)", pick("usage:", "uso:"));
        return ExitCode::FAILURE;
    };
    let (input, output) = (std::path::PathBuf::from(input), std::path::PathBuf::from(output));
    let format = match output.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => export::Format::Html,
        Some("docx") => export::Format::Docx,
        Some("pdf") => export::Format::Pdf,
        _ => {
            eprintln!(
                "{}",
                pick("The output must end in .html, .docx or .pdf.", "La salida debe terminar en .html, .docx o .pdf.")
            );
            return ExitCode::FAILURE;
        }
    };
    let doc = match doc::Doc::open(&input) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{}", e.human(&input));
            return ExitCode::FAILURE;
        }
    };
    let base = input.canonicalize().ok().and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    match export::export(&doc.text, base, format, &output) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// ¿La barra de título del sistema en vez de la propia?
fn system_titlebar() -> bool {
    std::env::var_os("IUREDITOR_SYSTEM_TITLEBAR").is_some_and(|v| v == "1")
}

struct Window(app::EditorApp);

/// Presentación sin espera de vsync (como el BUG-FREEZE de IureDesk): con FIFO, Wayland + NVIDIA
/// deja `get_current_texture` bloqueado cuando la ventana está tapada, en otro escritorio o sin
/// foco, y la app deja de responder un rato (al reabrirla vuelve a ir rápido). `AutoNoVsync`
/// (Immediate → Mailbox → Fifo) no espera al compositor; como solo se repinta cuando hay cambios,
/// no gasta más.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    eframe::egui_wgpu::WgpuConfiguration {
        surface: eframe::egui_wgpu::SurfaceConfig {
            present_mode: eframe::wgpu::PresentMode::AutoNoVsync,
            desired_maximum_frame_latency: Some(2),
        },
        ..Default::default()
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
    }

    /// Tras mover o redimensionar la ventana con la barra propia, el botón soltado que el
    /// compositor se queda (si no, el cursor de la esquina se quedaba pegado).
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        iurefficient_ui::window::release_after_os_drag(ctx, raw_input);
    }

    /// El fondo del tema (el de eframe es casi negro y se asomaba en modo claro).
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
}

#[cfg(test)]
mod tests {
    /// Sin la función `clipboard` de eframe, egui solo pega lo copiado dentro de la app (no lo de
    /// una página web); sin `links`, no abre direcciones.
    #[test]
    fn eframe_has_the_system_clipboard_and_links() {
        let manifest = include_str!("../Cargo.toml");
        let line = manifest.lines().find(|l| l.starts_with("eframe")).unwrap_or_default();
        assert!(line.contains("\"clipboard\"") && line.contains("\"links\""), "{line}");
    }

    #[test]
    fn surfaces_never_wait_for_vsync() {
        // Con vsync, Wayland + NVIDIA congelaba la ventana tapada o sin foco.
        assert_eq!(super::wgpu_options().surface.present_mode, eframe::wgpu::PresentMode::AutoNoVsync);
    }
}
