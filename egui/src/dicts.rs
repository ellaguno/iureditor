//! Diccionarios de español (México) e inglés (EE. UU.) dentro del programa
//! (`assets/diccionarios`, de LibreOffice): Windows y macOS no traen Hunspell, ni el AppImage en un
//! Linux sin `hunspell-es`. Se copian a la carpeta de datos (el corrector lee de carpetas) y se usan
//! después de los del sistema.

use std::path::Path;
use std::sync::Arc;

const FILES: [(&str, &[u8]); 4] = [
    ("es_MX.aff", include_bytes!("../assets/diccionarios/es_MX.aff")),
    ("es_MX.dic", include_bytes!("../assets/diccionarios/es_MX.dic")),
    ("en_US.aff", include_bytes!("../assets/diccionarios/en_US.aff")),
    ("en_US.dic", include_bytes!("../assets/diccionarios/en_US.dic")),
];

/// Deja los diccionarios incluidos en `dir` (si faltan o cambiaron). `false` si no se pudo.
pub(crate) fn install(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    FILES.iter().all(|(name, data)| {
        let p = dir.join(name);
        if std::fs::metadata(&p).is_ok_and(|m| m.len() == data.len() as u64) {
            return true;
        }
        let tmp = dir.join(format!(".{name}.tmp"));
        std::fs::write(&tmp, data).is_ok() && std::fs::rename(&tmp, &p).is_ok()
    })
}

/// El corrector: diccionarios del sistema y, detrás, los incluidos.
pub(crate) fn speller() -> Arc<iure_doc_ui::Speller> {
    let personal = iure_doc_ui::spell::personal_path("iureditor");
    let mut dirs = iure_doc_ui::spell::default_dirs();
    if !cfg!(test)
        && let Some(d) = crate::drafts::data_dir().map(|d| d.join("diccionarios"))
        && install(&d)
    {
        dirs.push(d);
    }
    iure_doc_ui::Speller::new(&["es", "en"], dirs, personal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_dictionaries_load_and_check() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("diccionarios");
        assert!(install(&dir));
        assert!(install(&dir), "segunda vez: ya están");
        // Solo los incluidos (sin los del sistema).
        let sp = iure_doc_ui::Speller::new(&["es", "en"], vec![dir], None);
        for _ in 0..200 {
            if sp.languages().len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(sp.languages(), vec!["es_MX".to_string(), "en_US".to_string()]);
        assert!(sp.check("ortografía"));
        assert!(sp.check("computadora"));
        assert!(sp.check("spelling"));
        assert!(!sp.check("ortografiaa"));
    }
}
