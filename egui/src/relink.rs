//! Al renombrar una nota en el panel, como Obsidian: los enlaces de las demás notas de la carpeta
//! que apuntaban a ella (`[[Nombre]]`, `[[carpeta/Nombre#título|alias]]`, `![[Nombre]]` y
//! `[texto](Nombre.md)`) pasan a apuntar al nombre nuevo.
//!
//! Primero se cuentan (en otro hilo) y se pregunta; al aceptar se reescriben. Un enlace apunta a la
//! nota si, con los nombres de antes, se resolvía a ella (las mismas reglas que Ctrl+clic: ver
//! [`crate::notes::resolve_in`]); un `[[Acta]]` que llevaba a otra «Acta» no se toca. El texto
//! fuera de los enlaces y los bloques de código quedan igual.

use std::path::{Component, Path, PathBuf};

/// Archivo más grande que se lee.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Notas que se revisan como mucho.
const MAX_FILES: usize = 10_000;

/// Un renombrado: la carpeta de las notas, el archivo de antes y el de ahora (en la misma carpeta).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Renamed {
    pub root: PathBuf,
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Las notas que habría que cambiar y cuántos enlaces en cada una.
pub(crate) type Plan = Vec<(PathBuf, usize)>;

/// Quita `.` y resuelve `..` sin tocar el disco.
fn normal(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// `%20` y los demás `%XX` (UTF-8); lo que no es un escape válido se queda como está.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if c == b'%'
            && let Some(h) = b.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(h).unwrap_or("x"), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(c);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// La ruta de `to` desde la carpeta `dir`, con `/` (`../otra/Nota.md`).
fn relative(dir: &Path, to: &Path) -> Option<String> {
    let (dir, to) = (normal(dir), normal(to));
    let d: Vec<_> = dir.components().collect();
    let t: Vec<_> = to.components().collect();
    let same = d.iter().zip(&t).take_while(|(a, b)| a == b).count();
    if same == 0 {
        return None;
    }
    let mut parts: Vec<String> = d.iter().skip(same).map(|_| "..".to_string()).collect();
    parts.extend(t.iter().skip(same).map(|c| c.as_os_str().to_string_lossy().into_owned()));
    Some(parts.join("/"))
}

impl Renamed {
    /// Las notas de la carpeta tal como estaban antes de renombrar.
    fn before(&self, after: &[PathBuf]) -> Vec<PathBuf> {
        after.iter().map(|p| if *p == self.to { self.from.clone() } else { p.clone() }).collect()
    }

    /// El destino nuevo para un `[[destino]]` que apuntaba a la nota: el mismo estilo (con o sin
    /// carpeta, con o sin `.md`), y la ruta completa si así llevaría a otra nota.
    fn new_target(&self, old: &str, file: &Path, after: &[PathBuf]) -> String {
        let ext = old.ends_with(".md");
        let name = self.to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let name = if ext { format!("{name}.md") } else { name };
        let cand = match old.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{name}"),
            None => name,
        };
        if crate::notes::resolve_in(&self.root, after, &cand, Some(file)).as_deref() == Some(self.to.as_path()) {
            return cand;
        }
        let key = crate::notes::key_of(&self.root, &self.to).unwrap_or(cand);
        if ext { format!("{key}.md") } else { key }
    }

    /// ¿La nota cambió de carpeta (no solo de nombre)?
    fn moved(&self) -> bool {
        self.from.parent() != self.to.parent()
    }

    /// El destino nuevo de un `[texto](destino)` o `![](imagen)` de la nota que estaba en `before`
    /// y ahora está en `after`: si apuntaba a la nota renombrada, a su ruta nueva; si es la nota
    /// movida, sus rutas relativas (imágenes, otros archivos) desde su carpeta nueva.
    fn new_dest(&self, dest: &str, before: &Path, after: &Path) -> Option<String> {
        let (path, anchor) = match dest.split_once('#') {
            Some((p, a)) => (p, Some(a)),
            None => (dest, None),
        };
        let lower = path.to_ascii_lowercase();
        if path.is_empty()
            || lower.contains("://")
            || lower.starts_with("mailto:")
            || lower.starts_with("data:")
            || Path::new(path).is_absolute()
        {
            return None;
        }
        let target = normal(&before.parent()?.join(percent_decode(path)));
        let mut out = if target == normal(&self.from) {
            let name = self.to.file_name()?.to_string_lossy().into_owned();
            if self.moved() {
                relative(after.parent()?, &self.to)?
            } else {
                // Mismo estilo: solo cambia el nombre.
                match path.rsplit_once('/') {
                    Some((d, _)) => format!("{d}/{name}"),
                    None => name,
                }
            }
        } else if self.moved() && before == self.from && target.exists() {
            relative(after.parent()?, &target)?
        } else {
            return None;
        };
        // Sin espacios crudos: un destino de Markdown se corta en el espacio.
        if path.contains('%') || out.contains(' ') {
            out = out.replace(' ', "%20");
        }
        if let Some(a) = anchor {
            out.push('#');
            out.push_str(a);
        }
        Some(out)
    }

    /// `text` (la nota `file`, con su ruta de ahora) con los enlaces a la nota cambiados, y
    /// cuántos cambiaron. `after`: las notas de la carpeta ya renombrada.
    pub(crate) fn rewrite(&self, text: &str, file: &Path, after: &[PathBuf]) -> (String, usize) {
        let before = self.before(after);
        let file_before = if file == self.to { self.from.as_path() } else { file };
        let mut out = String::with_capacity(text.len());
        let mut n = 0usize;
        let mut fence = false;
        for line in text.split_inclusive('\n') {
            let t = line.trim_start();
            if t.starts_with("```") || t.starts_with("~~~") {
                fence = !fence;
                out.push_str(line);
                continue;
            }
            if fence {
                out.push_str(line);
                continue;
            }
            let mut rest = line;
            while !rest.is_empty() {
                let wiki = rest.find("[[");
                let md = rest.find("](");
                match (wiki, md) {
                    (Some(w), m) if m.is_none_or(|m| w < m) => {
                        let s = w + 2;
                        let Some(len) = rest.get(s..).and_then(|r| r.find("]]")) else {
                            out.push_str(rest);
                            break;
                        };
                        let inner = rest.get(s..s + len).unwrap_or("");
                        let cut = inner.find(['|', '#']).unwrap_or(inner.len());
                        let target = inner.get(..cut).unwrap_or("").trim();
                        out.push_str(rest.get(..s).unwrap_or(""));
                        let points = !target.is_empty()
                            && !inner.contains(['[', ']'])
                            && crate::notes::resolve_in(&self.root, &before, target, Some(file_before)).as_deref()
                                == Some(self.from.as_path());
                        let new = points.then(|| self.new_target(target, file, after)).filter(|t| t != target);
                        if let Some(new) = new {
                            out.push_str(&new);
                            out.push_str(inner.get(cut..).unwrap_or(""));
                            n += 1;
                        } else {
                            out.push_str(inner);
                        }
                        out.push_str("]]");
                        rest = rest.get(s + len + 2..).unwrap_or("");
                    }
                    (_, Some(m)) => {
                        let s = m + 2;
                        out.push_str(rest.get(..s).unwrap_or(""));
                        let tail = rest.get(s..).unwrap_or("");
                        // El destino llega hasta `)` o hasta un espacio (` "título"`).
                        let end = tail.find([')', ' ']).unwrap_or(tail.len());
                        let dest = tail.get(..end).unwrap_or("");
                        match tail.get(end..).filter(|r| r.starts_with([')', ' '])).and(self.new_dest(
                            dest,
                            file_before,
                            file,
                        )) {
                            Some(new) => {
                                out.push_str(&new);
                                n += 1;
                            }
                            None => out.push_str(dest),
                        }
                        rest = tail.get(end..).unwrap_or("");
                    }
                    _ => {
                        out.push_str(rest);
                        break;
                    }
                }
            }
        }
        (out, n)
    }
}

/// Las notas de `files` (la carpeta ya renombrada) con enlaces a la nota renombrada.
pub(crate) fn plan(r: &Renamed, files: &[PathBuf]) -> Plan {
    let mut out = Vec::new();
    for p in files.iter().take(MAX_FILES) {
        if std::fs::metadata(p).map_or(true, |m| m.len() > MAX_BYTES) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(p) else { continue };
        if !text.contains("[[") && !text.contains("](") {
            continue;
        }
        let (_, n) = r.rewrite(&text, p, files);
        if n > 0 {
            out.push((p.clone(), n));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Renamed, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("casos/otro")).unwrap();
        for f in ["casos/Acta.md", "casos/otro/Acta.md", "casos/Indice.md", "Notas de junta.md"] {
            std::fs::write(root.join(f), "").unwrap();
        }
        std::fs::rename(root.join("casos/Acta.md"), root.join("casos/Acta final.md")).unwrap();
        let r = Renamed { root: root.clone(), from: root.join("casos/Acta.md"), to: root.join("casos/Acta final.md") };
        let files = crate::sidebar::list_docs(&root);
        (dir, r, files)
    }

    #[test]
    fn wiki_links_follow_the_rename() {
        let (_d, r, files) = setup();
        let here = r.root.join("casos/Indice.md");
        let text =
            "Ver [[Acta]], [[acta#Pagos|el acta]] y ![[Acta]].\n```\n[[Acta]]\n```\n[[Otra]] [[casos/Acta.md]]\n";
        let (out, n) = r.rewrite(text, &here, &files);
        assert_eq!(n, 4);
        assert_eq!(
            out,
            "Ver [[Acta final]], [[Acta final#Pagos|el acta]] y ![[Acta final]].\n```\n[[Acta]]\n```\n[[Otra]] [[casos/Acta final.md]]\n"
        );
    }

    #[test]
    fn a_link_to_another_note_of_the_same_name_is_left_alone() {
        let (_d, r, files) = setup();
        // Desde `casos/otro/`, `[[Acta]]` llevaba a su vecina, no a la renombrada.
        let here = r.root.join("casos/otro/Acta.md");
        let (out, n) = r.rewrite("[[Acta]] y [[casos/Acta]]", &here, &files);
        assert_eq!((out.as_str(), n), ("[[Acta]] y [[casos/Acta final]]", 1));
    }

    #[test]
    fn markdown_links_follow_the_rename() {
        let (_d, r, files) = setup();
        let top = r.root.join("Notas de junta.md");
        let (out, n) = r.rewrite(
            "[a](casos/Acta.md#pagos) [b](./casos/Acta.md \"t\") [c](Acta.md) [d](https://x.mx/Acta.md)",
            &top,
            &files,
        );
        assert_eq!(n, 2);
        assert_eq!(
            out,
            "[a](casos/Acta%20final.md#pagos) [b](./casos/Acta%20final.md \"t\") [c](Acta.md) [d](https://x.mx/Acta.md)"
        );
        let inner = r.root.join("casos/otro/Acta.md");
        let (out, n) = r.rewrite("[x](../Acta.md)", &inner, &files);
        assert_eq!((out.as_str(), n), ("[x](../Acta%20final.md)", 1));
    }

    #[test]
    fn moving_a_note_fixes_paths_to_it_and_from_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("casos/assets")).unwrap();
        std::fs::create_dir_all(root.join("archivo")).unwrap();
        std::fs::write(root.join("casos/assets/sello.png"), "").unwrap();
        std::fs::write(root.join("casos/Indice.md"), "").unwrap();
        std::fs::write(root.join("archivo/Acta.md"), "").unwrap();
        let r = Renamed { root: root.clone(), from: root.join("casos/Acta.md"), to: root.join("archivo/Acta.md") };
        let files = crate::sidebar::list_docs(&root);
        // Quien enlaza a la nota: la ruta nueva, relativa a su carpeta.
        let (out, n) = r.rewrite("[a](Acta.md#x) [[casos/Acta]] [[Acta]]", &root.join("casos/Indice.md"), &files);
        assert_eq!((out.as_str(), n), ("[a](../archivo/Acta.md#x) [[archivo/Acta]] [[Acta]]", 2), "[[Acta]] ya sirve");
        // La nota movida: sus imágenes y enlaces siguen apuntando a lo mismo.
        let (out, n) = r.rewrite("![s](assets/sello.png) [i](Indice.md) [n](nada.md) [w](https://x.mx)", &r.to, &files);
        assert_eq!(out, "![s](../casos/assets/sello.png) [i](../casos/Indice.md) [n](nada.md) [w](https://x.mx)");
        assert_eq!(n, 2);
    }

    #[test]
    fn the_plan_counts_links_per_note() {
        let (_d, r, files) = setup();
        std::fs::write(r.root.join("casos/Indice.md"), "[[Acta]] [[Acta]]\n").unwrap();
        std::fs::write(r.root.join("Notas de junta.md"), "sin enlaces [[Nada]]\n").unwrap();
        let p = plan(&r, &files);
        assert_eq!(p, vec![(r.root.join("casos/Indice.md"), 2)]);
    }
}
