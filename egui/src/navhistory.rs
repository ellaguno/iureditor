//! Atrás y Adelante (Alt+← / Alt+→, las flechas junto a las pestañas, los botones laterales del
//! ratón): las notas que se vieron, en orden, como en un navegador.
//!
//! Ver otra nota (abrirla, seguir un `[[enlace]]`, cambiar de pestaña) añade una visita y borra lo
//! que había adelante; Atrás y Adelante recorren la lista sin añadir. Una nota que ya no existe se
//! salta. Solo datos, probados sin ventana.
//!
//! Adaptado de `navhistory.rs` de NoteCraft (AlienTechSoftware, MIT o Apache-2.0; ver NOTICE).

use std::path::{Path, PathBuf};

/// Visitas anteriores que se guardan.
const LIMIT: usize = 100;

#[derive(Clone, Debug, Default)]
pub(crate) struct NavHistory {
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    current: Option<PathBuf>,
}

impl NavHistory {
    /// Una nota renombrada: sus visitas siguen al nombre nuevo.
    pub(crate) fn relocate(&mut self, from: &Path, to: &Path) {
        let remap = |p: &PathBuf| if p == from { to.to_path_buf() } else { p.clone() };
        self.back.iter_mut().for_each(|p| *p = remap(p));
        self.forward.iter_mut().for_each(|p| *p = remap(p));
        self.current = self.current.as_ref().map(remap);
    }

    /// Se ve otra nota. La que ya se está viendo no cuenta.
    pub(crate) fn visit(&mut self, page: &Path) {
        if self.current.as_deref() == Some(page) {
            return;
        }
        if let Some(was) = self.current.take() {
            self.back.push(was);
            if self.back.len() > LIMIT {
                self.back.remove(0);
            }
        }
        self.forward.clear();
        self.current = Some(page.to_path_buf());
    }

    pub(crate) fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub(crate) fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn current(&self) -> Option<&Path> {
        self.current.as_deref()
    }

    /// La nota anterior que aún existe (las que no, se descartan). `None`: no hay a dónde ir.
    pub(crate) fn back(&mut self, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
        while let Some(c) = self.back.pop() {
            if exists(&c) {
                if let Some(was) = self.current.replace(c.clone()) {
                    self.forward.push(was);
                }
                return Some(c);
            }
        }
        None
    }

    /// Lo mismo, hacia adelante.
    pub(crate) fn forward(&mut self, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
        while let Some(c) = self.forward.pop() {
            if exists(&c) {
                if let Some(was) = self.current.replace(c.clone()) {
                    self.back.push(was);
                }
                return Some(c);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    fn all(_: &Path) -> bool {
        true
    }

    #[test]
    fn back_and_forward_walk_the_visits_in_order() {
        let mut h = NavHistory::default();
        assert_eq!(h.back(all), None);
        for page in ["a", "b", "c"] {
            h.visit(&p(page));
        }
        h.visit(&p("c"));
        assert_eq!(h.back(all), Some(p("b")));
        assert_eq!(h.back(all), Some(p("a")));
        assert_eq!(h.back(all), None, "al principio");
        assert_eq!(h.forward(all), Some(p("b")));
        assert_eq!(h.forward(all), Some(p("c")));
        assert_eq!(h.forward(all), None, "al final");
    }

    #[test]
    fn a_new_visit_drops_what_was_ahead() {
        let mut h = NavHistory::default();
        for page in ["a", "b", "c"] {
            h.visit(&p(page));
        }
        h.back(all);
        h.back(all);
        h.visit(&p("d"));
        assert!(!h.can_forward());
        assert_eq!(h.back(all), Some(p("a")));
    }

    #[test]
    fn gone_notes_are_skipped_and_renames_followed() {
        let mut h = NavHistory::default();
        for page in ["a", "b", "c", "d"] {
            h.visit(&p(page));
        }
        h.relocate(Path::new("b"), Path::new("b2"));
        assert_eq!(h.back(|q| q != Path::new("c")), Some(p("b2")), "c ya no existe");
        assert_eq!(h.back(|_| false), None);
        assert_eq!(h.current(), Some(Path::new("b2")));
    }

    #[test]
    fn only_the_last_hundred_are_kept() {
        let mut h = NavHistory::default();
        for i in 0..250 {
            h.visit(&p(&format!("n{i}")));
        }
        assert_eq!(h.back.len(), LIMIT);
        assert_eq!(h.back(all), Some(p("n248")));
    }
}
