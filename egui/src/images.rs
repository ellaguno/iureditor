//! Dónde van las imágenes pegadas, soltadas o insertadas: en `assets/` junto al documento (como la
//! 1.x). Un documento sin título aún no tiene carpeta: sus imágenes van a una carpeta propia de la
//! pestaña dentro de los datos de la app, y al guardarlo (o con «Guardar como» en otra carpeta) las
//! que el texto usa se copian junto al documento con la misma ruta relativa.

use std::path::{Path, PathBuf};

/// Imágenes que se copian como mucho al guardar.
const MAX_IMAGES: usize = 500;

/// La carpeta de las imágenes de un documento: la suya o, sin título, la de la pestaña `tab`.
pub(crate) fn base(doc: Option<&Path>, tab: u64) -> Option<PathBuf> {
    match doc {
        Some(p) => p.parent().map(Path::to_path_buf),
        None => crate::drafts::data_dir().map(|d| d.join("sin-titulo").join(format!("{}-{tab}", std::process::id()))),
    }
}

/// Las rutas relativas de las imágenes del texto (`![…](assets/x.png)`), sin direcciones web,
/// rutas absolutas ni `..`.
pub(crate) fn relative_images(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, _) in text.match_indices("![") {
        let Some(rest) = text.get(i + 2..) else { continue };
        let Some(close) = rest.find("](") else { continue };
        let Some(after) = rest.get(close + 2..) else { continue };
        let Some(end) = after.find(')') else { continue };
        let target = after.get(..end).unwrap_or("").trim();
        // `![x](ruta "título")`
        let target = target.split_once(" \"").map_or(target, |(t, _)| t).trim_matches(['<', '>']);
        let p = Path::new(target);
        let ok = !target.is_empty()
            && !target.contains("://")
            && !target.starts_with("data:")
            && p.is_relative()
            && p.components().all(|c| matches!(c, std::path::Component::Normal(_)));
        if ok && !out.iter().any(|o| o == target) {
            out.push(target.to_string());
            if out.len() >= MAX_IMAGES {
                break;
            }
        }
    }
    out
}

/// Copia de `from` a `to` las imágenes que usa `text` y que faltan allá. Devuelve cuántas.
pub(crate) fn carry(text: &str, from: &Path, to: &Path) -> usize {
    if from == to {
        return 0;
    }
    let mut n = 0;
    for rel in relative_images(text) {
        let (src, dst) = (from.join(&rel), to.join(&rel));
        if !src.is_file() || dst.exists() {
            continue;
        }
        if let Some(parent) = dst.parent()
            && std::fs::create_dir_all(parent).is_ok()
            && std::fs::copy(&src, &dst).is_ok()
        {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_local_relative_images() {
        let t = "![a](assets/a.png) y ![b](assets/b.png \"t\")\n![w](https://x/y.png) ![abs](/etc/x.png)\n\
                 ![up](../x.png) ![d](data:image/png;base64,AA) ![a otra vez](assets/a.png) [no](assets/c.png)";
        assert_eq!(relative_images(t), vec!["assets/a.png", "assets/b.png"]);
    }

    #[test]
    fn carries_used_images_to_the_new_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (from, to) = (tmp.path().join("temp"), tmp.path().join("docs"));
        std::fs::create_dir_all(from.join("assets")).unwrap();
        std::fs::create_dir_all(to.join("assets")).unwrap();
        std::fs::write(from.join("assets/usada.png"), b"png").unwrap();
        std::fs::write(from.join("assets/borrada.png"), b"png").unwrap();
        std::fs::write(from.join("assets/ya.png"), b"nueva").unwrap();
        std::fs::write(to.join("assets/ya.png"), b"vieja").unwrap();
        let text = "![x](assets/usada.png)\n\n![y](assets/ya.png)\n\n![z](assets/falta.png)";
        assert_eq!(carry(text, &from, &to), 1);
        assert!(to.join("assets/usada.png").is_file());
        assert!(!to.join("assets/borrada.png").exists(), "solo las que usa el texto");
        assert_eq!(std::fs::read(to.join("assets/ya.png")).unwrap(), b"vieja", "no pisa nada");
        assert_eq!(carry(text, &to, &to), 0);
    }
}
