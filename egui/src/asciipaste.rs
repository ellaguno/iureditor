//! Texto plano pegado desde una terminal (port de `src/lib/asciiPaste.ts` de la versión Tauri).
//!
//! 1. [`normalize`]: fines de línea CRLF/CR → LF y sin espacios al final de cada línea (las
//!    terminales rellenan las líneas con espacios hasta el ancho de la ventana).
//! 2. [`dedent_list_blocks`]: los bloques que son solo elementos de lista pierden su sangría
//!    común (con 4+ espacios Markdown los volvía bloque de código).
//! 3. [`ascii_to_markdown`]: tablas ASCII (`+---+` de MySQL/psql o cajas Unicode `┌─┬─┐`) →
//!    tablas Markdown de pipes; los diagramas ASCII (cajas con flechas, árboles `├──`) van en un
//!    bloque ```` ```text ```` para conservar el monoespaciado.
//!
//! [`convert_paste`] lo aplica al texto que egui va a pegar, antes de que lo vea el editor.

/// Cambia el texto de los `Paste` de este cuadro por su Markdown si traen tablas o diagramas
/// ASCII. Va antes del editor: así éste ya no lo cambia por el HTML del portapapeles (el texto
/// pegado ya no es el del portapapeles), que en las terminales es un `<div>` por línea.
pub fn convert_paste(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        for e in &mut i.events {
            if let egui::Event::Paste(t) = e
                && let Some(md) = convert(t)
            {
                *t = md;
            }
        }
    });
}

/// El Markdown del texto pegado, si hubo alguna tabla o diagrama que convertir.
pub fn convert(text: &str) -> Option<String> {
    let text = dedent_list_blocks(&normalize(text));
    ascii_to_markdown(&text)
}

/// CRLF, CR sueltos y CR duplicados → LF; sin espacios ni tabuladores al final de cada línea.
pub fn normalize(text: &str) -> String {
    let unified = collapse_cr_runs(text);
    unified
        .as_deref()
        .unwrap_or(text)
        .split('\n')
        .map(|l| l.trim_end_matches([' ', '\t', '\u{a0}']))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `\r*\n` y `\r` sueltos → `\n` (como el regex `/\r*\n|\r/g` del original: `\r\r\n`, de dos
/// conversiones de fin de línea, cuenta como un solo salto).
fn collapse_cr_runs(text: &str) -> Option<String> {
    if !text.contains('\r') {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            let mut crs = 1;
            while chars.peek() == Some(&'\r') {
                chars.next();
                crs += 1;
            }
            if chars.peek() == Some(&'\n') {
                chars.next();
                out.push('\n');
            } else {
                out.extend(std::iter::repeat_n('\n', crs));
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// `- x`, `* x`, `+ x`, `1. x`, `2) x`.
fn is_list_item(line: &str) -> bool {
    let t = line.trim_start();
    let rest = if let Some(r) = t.strip_prefix(['-', '*', '+']) {
        r
    } else {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return false;
        }
        match t[digits..].strip_prefix(['.', ')']) {
            Some(r) => r,
            None => return false,
        }
    };
    let after = rest.trim_start();
    after.len() < rest.len() && !after.is_empty()
}

/// Quita la sangría común de los bloques (separados por líneas en blanco) que son solo
/// elementos de lista.
pub fn dedent_list_blocks(text: &str) -> String {
    fn flush(block: &mut Vec<&str>, out: &mut Vec<String>) {
        if block.iter().all(|l| is_list_item(l)) {
            let indent = block.iter().map(|l| l.len() - l.trim_start_matches(' ').len()).min().unwrap_or(0);
            out.extend(block.iter().map(|l| l.get(indent..).unwrap_or(l).to_string()));
        } else {
            out.extend(block.iter().map(|l| l.to_string()));
        }
        block.clear();
    }
    let mut out = Vec::new();
    let mut block = Vec::new();
    for line in text.split('\n') {
        if line.is_empty() {
            flush(&mut block, &mut out);
            out.push(String::new());
        } else {
            block.push(line);
        }
    }
    flush(&mut block, &mut out);
    out.join("\n")
}

// ── Clasificación de líneas ─────────────────────────────────────────────────

fn is_box_char(c: char) -> bool {
    ('\u{2500}'..='\u{257f}').contains(&c)
}

/// Cajas, flechas y figuras geométricas Unicode.
fn is_draw_char(c: char) -> bool {
    is_box_char(c) || ('\u{2190}'..='\u{21ff}').contains(&c) || ('\u{25a0}'..='\u{25ff}').contains(&c)
}

fn is_vbar(c: char) -> bool {
    matches!(c, '|' | '│' | '║' | '┃')
}

/// Borde estilo MySQL: `+----+----+` (admite `=` y `:`).
fn is_plus_border(line: &str) -> bool {
    let t = line.trim();
    let Some(inner) = t.strip_prefix('+').and_then(|r| r.strip_suffix('+')) else { return false };
    !inner.is_empty()
        && inner.split('+').all(|seg| !seg.is_empty() && seg.chars().all(|c| matches!(c, '-' | '=' | ':')))
}

/// Borde de caja Unicode: solo caracteres de caja y algún trazo horizontal (`┌─┬─┐`, `╚═╩═╝`).
fn is_box_border(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(is_box_char) && t.chars().any(|c| matches!(c, '─' | '━' | '═'))
}

fn is_border_line(line: &str) -> bool {
    is_plus_border(line) || is_box_border(line)
}

/// Fila de tabla: empieza y termina con un delimitador vertical.
fn is_pipe_row(line: &str) -> bool {
    let t = line.trim();
    let mut cs = t.chars();
    matches!((cs.next(), cs.next_back()), (Some(a), Some(b)) if is_vbar(a) && is_vbar(b)) && cs.next().is_some()
}

/// Separador de psql sin bordes: `----+------+----`.
fn is_psql_sep(line: &str) -> bool {
    let t = line.trim();
    let parts: Vec<&str> = t.split('+').collect();
    parts.len() >= 2
        && parts.iter().all(|p| {
            let p = p.strip_prefix(':').unwrap_or(p);
            let p = p.strip_suffix(':').unwrap_or(p);
            !p.is_empty() && p.chars().all(|c| c == '-')
        })
}

/// Línea de puro trazo ASCII (sin espacios): `|`, `v`, `+--->`.
fn is_pure_trace(compact: &str) -> bool {
    !compact.is_empty() && compact.chars().all(|c| "+-|\\/<>^v.:*_".contains(c))
}

fn compact(line: &str) -> String {
    line.chars().filter(|c| !c.is_whitespace()).collect()
}

/// ¿La línea parece parte de un diagrama ASCII?
fn is_diagram_line(line: &str) -> bool {
    // Un elemento de lista con una flecha (`- a → b`) es prosa; solo cuenta con trazos de caja.
    if is_list_item(line) && !line.chars().any(is_box_char) {
        return false;
    }
    let c = compact(line);
    if c.is_empty() {
        return false;
    }
    if c.chars().any(is_draw_char) || is_pure_trace(&c) {
        return true;
    }
    let structural = c.chars().filter(|ch| "+-|\\/<>^_=.".contains(*ch)).count();
    structural >= 2 && structural as f32 / c.chars().count() as f32 >= 0.3
}

/// ¿Alguna línea es una señal fuerte de diagrama, o todo el bloque es puro trazo?
fn has_strong_diagram_line(run: &[&str]) -> bool {
    run.iter().any(|l| {
        let t = l.trim();
        let boxed = t.chars().count() >= 2
            && t.starts_with(['+', '|'])
            && t.ends_with(['+', '|']);
        let dashes = t
            .chars()
            .fold((0, 0), |(cur, best), c| {
                let cur = if matches!(c, '-' | '+') { cur + 1 } else { 0 };
                (cur, best.max(cur))
            })
            .1
            >= 4;
        l.chars().any(is_draw_char) || is_plus_border(l) || boxed || dashes
    }) || run.iter().all(|l| is_pure_trace(&compact(l)))
}

// ── Tablas ──────────────────────────────────────────────────────────────────

fn split_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix(is_vbar).unwrap_or(t);
    let t = t.trim_end();
    let t = t.strip_suffix(is_vbar).unwrap_or(t);
    // Una barra dentro de una celda rompería la tabla Markdown.
    t.split(is_vbar).map(|c| c.trim().to_string()).collect()
}

fn markdown_table(rows: &[Vec<String>]) -> Vec<String> {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let fmt = |r: &Vec<String>| {
        let cells: Vec<&str> = (0..cols).map(|k| r.get(k).map_or("", String::as_str)).collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut rows = rows.iter();
    let mut out: Vec<String> = rows.next().map(fmt).into_iter().collect();
    out.push(format!("| {} |", vec!["---"; cols].join(" | ")));
    out.extend(rows.map(fmt));
    out
}

// ── Conversión ──────────────────────────────────────────────────────────────

/// El texto con sus tablas y diagramas ASCII en Markdown, o `None` si no había ninguno.
pub fn ascii_to_markdown(source: &str) -> Option<String> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut changed = false;
    // Índice en `out` del cierre del último fence: si entre él y el bloque actual solo hay
    // líneas en blanco, se funden en un solo fence (caja, flecha, caja).
    let mut last_fence_close: Option<usize> = None;

    fn push_blank(out: &mut Vec<String>) {
        if out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
    }
    let emit_table = |out: &mut Vec<String>, rows: &[Vec<String>]| {
        push_blank(out);
        out.extend(markdown_table(rows));
        out.push(String::new());
    };
    let emit_fence = |out: &mut Vec<String>, last: &mut Option<usize>, body: &[&str]| {
        let body = body.iter().map(|l| l.trim_end().to_string());
        match *last {
            Some(close) if out.iter().skip(close + 1).all(String::is_empty) => {
                let blanks = out.len() - (close + 1);
                out.truncate(close);
                out.extend(std::iter::repeat_n(String::new(), blanks));
                out.extend(body);
            }
            _ => {
                push_blank(out);
                out.push("```text".into());
                out.extend(body);
            }
        }
        out.push("```".into());
        *last = Some(out.len() - 1);
        out.push(String::new());
    };

    let traced = |l: &str| is_border_line(l) || is_pipe_row(l) || is_diagram_line(l);
    let mut i = 0;
    let at = |k: usize| lines.get(k).copied();
    while let Some(line) = at(i) {

        if traced(line) {
            let mut j = i;
            while at(j).is_some_and(traced) {
                j += 1;
            }
            let run = lines.get(i..j).unwrap_or_default();
            let borders = run.iter().filter(|l| is_border_line(l)).count();
            let pipe_rows: Vec<&str> = run.iter().copied().filter(|l| is_pipe_row(l)).collect();
            let pure_table = run.iter().all(|l| is_border_line(l) || is_pipe_row(l));

            if pure_table && borders == 0 {
                // Solo filas de pipes: quizá ya es una tabla Markdown.
                out.extend(run.iter().map(|l| l.to_string()));
            } else if pure_table && pipe_rows.len() >= 2 {
                let rows: Vec<Vec<String>> = pipe_rows.iter().map(|l| split_cells(l)).collect();
                if rows.iter().map(Vec::len).max().unwrap_or(0) >= 2 {
                    emit_table(&mut out, &rows);
                    changed = true;
                } else if has_strong_diagram_line(run) {
                    // Caja de una sola columna: arte ASCII, no una tabla.
                    emit_fence(&mut out, &mut last_fence_close, run);
                    changed = true;
                } else {
                    out.extend(run.iter().map(|l| l.to_string()));
                }
            } else if run.len() >= 2 && has_strong_diagram_line(run) {
                emit_fence(&mut out, &mut last_fence_close, run);
                changed = true;
            } else {
                out.extend(run.iter().map(|l| l.to_string()));
            }
            i = j;
            continue;
        }

        // Tabla psql sin bordes laterales: cabecera / ----+---- / filas.
        if line.contains('|') && at(i + 1).is_some_and(is_psql_sep) {
            let mut j = i + 2;
            while at(j).is_some_and(|l| l.contains('|') && !is_pipe_row(l)) {
                j += 1;
            }
            let rows: Vec<Vec<String>> = std::iter::once(line)
                .chain(lines.iter().copied().take(j).skip(i + 2))
                .map(|l| l.split('|').map(|c| c.trim().to_string()).collect())
                .collect();
            if rows.len() >= 2 && rows.first().is_some_and(|r| r.len() >= 2) {
                emit_table(&mut out, &rows);
                changed = true;
                i = j;
                continue;
            }
        }

        out.push(line.to_string());
        i += 1;
    }

    if !changed {
        return None;
    }
    let mut text = out.join("\n");
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caja_unicode_a_tabla() {
        let t = "  Tickets por cola\n\n  ┌────┬──────┐\n  │ id │ cola │\n  ├────┼──────┤\n  │ 5  │ Suscripción Individual │\n  ├────┼──────┤\n  │ 1, 36 │ Postmaster │\n  └────┴──────┘\n\n  - En total hay 252,800\n";
        let md = convert(t).unwrap();
        assert!(md.contains("| id | cola |\n| --- | --- |\n| 5 | Suscripción Individual |\n| 1, 36 | Postmaster |"), "{md}");
        assert!(md.contains("\n- En total"), "{md}");
        assert!(!md.contains('┌'), "{md}");
    }

    #[test]
    fn celdas_vacias_se_conservan() {
        let t = "┌───┬───┬───┐\n│ a │ b │ c │\n├───┼───┼───┤\n│ 1 │   │   │\n└───┴───┴───┘";
        assert_eq!(convert(t).unwrap(), "| a | b | c |\n| --- | --- | --- |\n| 1 |  |  |\n");
    }

    #[test]
    fn mysql_a_tabla() {
        let t = "+----+------+\r\n| id | name |\r\n+----+------+\r\n|  1 | x    |\r\n+----+------+\r\n";
        assert_eq!(convert(t).unwrap().trim_end(), "| id | name |\n| --- | --- |\n| 1 | x |");
    }

    #[test]
    fn psql_sin_bordes() {
        let t = " id | name\n----+------\n  1 | x\n  2 | y\n";
        assert_eq!(convert(t).unwrap().trim_end(), "| id | name |\n| --- | --- |\n| 1 | x |\n| 2 | y |");
    }

    #[test]
    fn diagrama_en_fence() {
        let t = "Flujo:\n┌─────┐\n│ App │\n└──┬──┘\n   ↓\n┌─────┐\n│ DB  │\n└─────┘";
        let md = convert(t).unwrap();
        assert!(md.starts_with("Flujo:\n\n```text\n┌─────┐"), "{md}");
        assert!(md.trim_end().ends_with("└─────┘\n```"), "{md}");
    }

    #[test]
    fn prosa_y_tablas_markdown_no_cambian() {
        assert_eq!(convert("Hola\nmundo - a -> b"), None);
        assert_eq!(convert("| a | b |\n| --- | --- |\n| 1 | 2 |"), None);
        assert_eq!(convert("- a → b\n- c"), None);
    }
}
