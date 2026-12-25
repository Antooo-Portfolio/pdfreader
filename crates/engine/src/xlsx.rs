//! Phase 2, « Exporter vers Excel » : écrit le classeur (.xlsx, ISO/IEC 29500) d'un document lu par `word`.
//!
//! Trois façons de ranger : une feuille par tableau, une par page, ou une seule. Les nombres et les dates
//! deviennent de vraies valeurs, avec un format qui les montre comme dans le PDF ; dans le doute (code
//! postal « 01000 », téléphone, date ambiguë), le texte reste du texte.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;

use crate::docx::{HEAD, REL, edges, escape, hex, plain, zipped};
use crate::embed::Face;
use crate::paragraph::Align;
use crate::word::{Border, Cell, Export, Item, Page, Para, Report, Run, Stroke, Table, Target};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
/// Limites d'Excel : lettres d'une case, lignes d'une feuille.
const MAX_TEXT: usize = 32_767;
const MAX_ROWS: usize = 1_048_576;
/// Largeur (en caractères) de la colonne d'une feuille sans tableau.
const TEXT_WIDTH: f32 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    /// Une feuille par tableau ; le texte autour est laissé de côté.
    Table,
    Page,
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Numbers {
    /// Séparateur décimal deviné d'après le document.
    Auto,
    Comma,
    Point,
    /// Tout reste en texte.
    Text,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetOptions {
    pub layout: Layout,
    pub numbers: Numbers,
    /// Langue où la virgule est décimale et où le jour vient avant le mois : tranche quand le document
    /// ne le dit pas. Sinon, une date ambiguë reste en texte.
    pub day_first: bool,
    /// Noms des feuilles : « Tableau », « Page ».
    pub table_name: String,
    pub page_name: String,
}

/* ---------------------------------------------------------------- nombres et dates */

/// Façon d'écrire les nombres dans ce document.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Habits {
    pub decimal: char,
    /// Jour avant le mois ; inconnu : les dates ambiguës restent en texte.
    pub day_first: Option<bool>,
}

const MONEY: [&str; 12] = ["€", "$", "£", "¥", "EUR", "USD", "GBP", "CHF", "CAD", "JPY", "F CFA", "kr"];

fn blanks(s: &str) -> String {
    s.trim().chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect()
}

/// Nombre dépouillé : signe, monnaie, pourcentage à part.
#[derive(Default)]
struct Bare {
    digits: String,
    negative: bool,
    brackets: bool,
    plus: bool,
    before: String,
    after: String,
    percent: Option<bool>,
}

fn bare(s: &str) -> Option<Bare> {
    let s = blanks(s);
    let mut out = Bare::default();
    let mut t = s.as_str();
    let sign = |t: &mut &str, out: &mut Bare| {
        if let Some(r) = t.strip_prefix(['-', '−', '–']) {
            (*t, out.negative) = (r.trim_start(), true);
        } else if let Some(r) = t.strip_prefix('+') {
            (*t, out.plus) = (r.trim_start(), true);
        }
    };
    if let Some(r) = t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        (t, out.negative, out.brackets) = (r.trim(), true, true);
    } else {
        sign(&mut t, &mut out);
    }
    if let Some(m) = MONEY.iter().find(|m| t.starts_with(**m)) {
        let r = &t[m.len()..];
        out.before = format!("{m}{}", if r.starts_with(' ') { " " } else { "" });
        t = r.trim_start();
        if !out.negative && !out.plus {
            sign(&mut t, &mut out);
        }
    } else if let Some(m) = MONEY.iter().find(|m| t.ends_with(**m)) {
        let r = &t[..t.len() - m.len()];
        out.after = format!("{}{m}", if r.ends_with(' ') { " " } else { "" });
        t = r.trim_end();
    } else if let Some(r) = t.strip_suffix('%') {
        out.percent = Some(r.ends_with(' '));
        t = r.trim_end();
    }
    // « $ (120) », « (6) % ».
    if !out.negative && let Some(r) = t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        (t, out.negative, out.brackets) = (r.trim(), true, true);
    }
    out.digits = t.to_string();
    let ok = t.starts_with(|c: char| c.is_ascii_digit()) && t.ends_with(|c: char| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_digit() || " .,'’".contains(c));
    ok.then_some(out)
}

/// Partie entière : ses chiffres, et si elle est écrite par milliers.
fn whole(s: &str, decimal: char) -> Option<(String, bool)> {
    let Some(sep) = s.chars().find(|c| !c.is_ascii_digit()) else { return (!s.is_empty()).then(|| (s.to_string(), false)) };
    if sep == decimal {
        return None;
    }
    let parts: Vec<&str> = s.split(sep).collect();
    let good = (1..=3).contains(&parts[0].len()) && parts[1..].iter().all(|p| p.len() == 3) && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()));
    good.then(|| (parts.concat(), true))
}

/// Valeur et format Excel d'un nombre qui s'écrit ainsi. `amounts` : il est dans une colonne de montants.
pub(crate) fn number(s: &str, decimal: char, amounts: bool) -> Option<(f64, String)> {
    let b = bare(s)?;
    let (int, frac) = match b.digits.split_once(decimal) {
        Some((i, f)) if !f.is_empty() && f.chars().all(|c| c.is_ascii_digit()) => (i, f),
        Some(_) => return None,
        None => (b.digits.as_str(), ""),
    };
    let (int, grouped) = whole(int, decimal)?;
    // « 01000 », « 06 123 456 » : des codes, pas des quantités. Au-delà de 15 chiffres, Excel arrondirait.
    if int.len() > 1 && int.starts_with('0') || int.len() + frac.len() > 15 {
        return None;
    }
    // « (3) » est un renvoi et « (2026) » une année, sauf parmi des montants ; « (3,00) » est négatif.
    let amount = !b.before.is_empty() || !b.after.is_empty() || b.percent.is_some();
    if b.brackets && !(amount || grouped || amounts || !frac.is_empty()) {
        return None;
    }
    let outside = s.trim_end().ends_with('%');
    let shift = frac.len() + if b.percent.is_some() { 2 } else { 0 };
    let v: f64 = format!("{}{int}{frac}e-{shift}", if b.negative { "-" } else { "" }).parse().ok()?;
    if !(amount || grouped || b.plus || b.brackets) && frac.is_empty() {
        return Some((v, "0".into()));
    }
    let quoted = |m: &str| if m.is_empty() { String::new() } else { format!("\"{m}\"") };
    let mut f = quoted(&b.before) + if grouped { "#,##0" } else { "0" };
    if !frac.is_empty() {
        f += ".";
        f.extend(std::iter::repeat_n('0', frac.len()));
    }
    f += &quoted(&b.after);
    match b.percent {
        Some(true) => f += "\" \"%",
        Some(false) => f += "%",
        None => {}
    }
    if b.brackets {
        // Le signe % reste hors des parenthèses, comme dans « (6) % ».
        let unit = match b.percent {
            Some(true) if outside => "\" \"%",
            Some(false) if outside => "%",
            _ => "",
        };
        f = format!("{f};({}){unit}", &f[..f.len() - unit.len()]);
    } else if b.plus {
        f = format!("+{f};-{f}");
    }
    Some((v, f))
}

/// Trois nombres d'une date et leur séparateur, si `s` y ressemble.
fn date_parts(s: &str) -> Option<([&str; 3], char)> {
    let sep = s.chars().find(|c| !c.is_ascii_digit()).filter(|c| "/.-".contains(*c))?;
    let p: Vec<&str> = s.split(sep).collect();
    let p: [&str; 3] = p.try_into().ok()?;
    p.iter().all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit())).then_some((p, sep))
}

/// Jours depuis l'origine d'Excel.
fn serial(y: i64, m: i64, d: i64) -> Option<f64> {
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1901..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days[(m - 1) as usize] {
        return None;
    }
    let before = |y: i64| y * 365 + y / 4 - y / 100 + y / 400;
    let n = before(y - 1) + days[..(m - 1) as usize].iter().sum::<i64>() + d;
    // Le 1er janvier 1901 est le jour 367 d'Excel.
    Some((n - (before(1900) + 1) + 367) as f64)
}

/// Valeur et format Excel d'une date écrite en chiffres.
pub(crate) fn date(s: &str, day_first: Option<bool>) -> Option<(f64, String)> {
    let s = s.trim();
    let (p, sep) = date_parts(s)?;
    let n = |i: usize| p[i].parse::<i64>().ok();
    if p[0].len() == 4 {
        let ok = sep == '-' && p[1].len() == 2 && p[2].len() == 2;
        return if ok { Some((serial(n(0)?, n(1)?, n(2)?)?, "yyyy\\-mm\\-dd".into())) } else { None };
    }
    // « 1.2.26 » peut être un numéro de paragraphe : une année courte veut deux chiffres partout.
    let short = p[2].len() == 2;
    if p[0].len() > 2 || p[1].len() > 2 || !(p[2].len() == 4 || short && p[0].len() == 2 && p[1].len() == 2 && sep == '/') {
        return None;
    }
    let year = if short { n(2)? + if n(2)? < 50 { 2000 } else { 1900 } } else { n(2)? };
    let day = if sep == '.' { true } else { day_first? };
    let (d, m) = if day { (n(0)?, n(1)?) } else { (n(1)?, n(0)?) };
    let part = |c: &str, len: usize| c.repeat(len);
    let (a, b) = if day { ("d", "m") } else { ("m", "d") };
    Some((serial(year, m, d)?, format!("{}\\{sep}{}\\{sep}{}", part(a, p[0].len()), part(b, p[1].len()), part("y", p[2].len()))))
}

/// Ce que les textes du document disent de ses habitudes ; `day_first` tranche dans le doute.
pub(crate) fn habits<'a>(texts: impl Iterator<Item = &'a str>, day_first: bool) -> Habits {
    let (mut comma, mut point, mut day, mut month) = (0, 0, 0, 0);
    for s in texts {
        if let Some((p, sep)) = date_parts(s.trim())
            && p[2].len() >= 2
            && p[0].len() <= 2
            && sep != '.'
        {
            let n = |i: usize| p[i].parse::<u32>().unwrap_or(0);
            day += usize::from((13..=31).contains(&n(0)) && (1..=12).contains(&n(1)));
            month += usize::from((13..=31).contains(&n(1)) && (1..=12).contains(&n(0)));
            continue;
        }
        let Some(b) = bare(s) else { continue };
        let d = &b.digits;
        let last = d.rfind([',', '.']);
        let Some(at) = last else { continue };
        let mark = d.as_bytes()[at] as char;
        let other = if mark == ',' { '.' } else { ',' };
        let tail = d.len() - at - 1;
        // Le dernier des deux est décimal ; seul et suivi de trois chiffres, il ne dit rien.
        let decimal = if d.matches(mark).count() > 1 {
            (whole(d, other).is_some()).then_some(other)
        } else if d.contains(other) || d.contains([' ', '\'', '’']) || tail != 3 || &d[..at] == "0" {
            number(d, mark, false).is_some().then_some(mark)
        } else {
            None
        };
        match decimal {
            Some(',') => comma += 1,
            Some(_) => point += 1,
            None => {}
        }
    }
    let decimal = if comma > point || comma == point && day_first { ',' } else { '.' };
    let day_first = match (day, month) {
        (0, 0) => day_first.then_some(true),
        (d, 0) if d > 0 => Some(true),
        (0, _) => Some(false),
        // Les deux dans le même document : rien n'est sûr.
        _ => None,
    };
    Habits { decimal, day_first }
}

/* ---------------------------------------------------------------- styles */

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Font {
    name: String,
    /// En demi-points.
    size: i32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    raise: i8,
    color: [u8; 3],
}

impl Font {
    fn of(r: &Run, faces: &[Face]) -> Font {
        let (s, f) = (&r.style, &faces[r.style.face]);
        Font { name: f.family.clone(), size: ((s.size * 2.0).round() as i32).clamp(2, 818), bold: f.bold, italic: f.italic, underline: s.underline, strike: s.strike, raise: s.raise, color: s.color }
    }

    /// `tag` : `name` dans les styles, `rFont` dans un texte à plusieurs styles.
    fn xml(&self, tag: &str) -> String {
        let mut x = String::new();
        for (on, t) in [(self.bold, "<b/>"), (self.italic, "<i/>"), (self.strike, "<strike/>"), (self.underline, "<u/>")] {
            if on {
                x += t;
            }
        }
        if self.raise != 0 {
            let _ = write!(x, "<vertAlign val=\"{}\"/>", if self.raise > 0 { "superscript" } else { "subscript" });
        }
        let _ = write!(x, "<sz val=\"{}\"/><color rgb=\"FF{}\"/><{tag} val=\"{}\"/>", f64::from(self.size) / 2.0, hex(self.color), escape(&self.name));
        x
    }
}

type Edge = Option<(&'static str, [u8; 3])>;

fn edge(b: &Border) -> Edge {
    b.map(|(w, c, s)| {
        let name = match s {
            Stroke::Double => "double",
            Stroke::Dotted => "dotted",
            Stroke::Plain if w < 1.4 => "thin",
            Stroke::Plain if w < 2.4 => "medium",
            Stroke::Plain => "thick",
        };
        (name, c)
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Look {
    font: Font,
    fill: Option<[u8; 3]>,
    /// Haut, gauche, bas, droite.
    edges: [Edge; 4],
    align: Option<&'static str>,
    wrap: bool,
    /// Vide : format standard.
    format: String,
    /// Case d'une colonne de montants : aide à lire, pas un style.
    amounts: bool,
}

/// Rang de chaque valeur différente, dans l'ordre d'arrivée.
struct Pool<T> {
    list: Vec<T>,
    known: HashMap<T, usize>,
}

impl<T: Clone + Eq + std::hash::Hash> Pool<T> {
    fn new(first: Vec<T>) -> Pool<T> {
        Pool { known: first.iter().cloned().enumerate().map(|(i, t)| (t, i)).collect(), list: first }
    }
    fn id(&mut self, t: &T) -> usize {
        if let Some(i) = self.known.get(t) {
            return *i;
        }
        self.list.push(t.clone());
        self.known.insert(t.clone(), self.list.len() - 1);
        self.list.len() - 1
    }
}

/* ---------------------------------------------------------------- feuilles */

enum Value {
    Empty,
    Text(usize),
    Number(f64),
}

#[derive(Default)]
struct Sheet {
    name: String,
    /// Cases par ligne : colonne, valeur, style.
    rows: Vec<Vec<(usize, Value, usize)>>,
    merges: Vec<[usize; 4]>,
    /// Largeurs en caractères.
    widths: Vec<f32>,
    heights: HashMap<usize, f32>,
    links: Vec<(usize, usize, String)>,
    landscape: bool,
    tables: usize,
}

impl Sheet {
    fn row(&mut self, r: usize) -> &mut Vec<(usize, Value, usize)> {
        if self.rows.len() <= r {
            self.rows.resize_with(r + 1, Vec::new);
        }
        &mut self.rows[r]
    }
    fn widen(&mut self, c: usize, w: f32) {
        if self.widths.len() <= c {
            self.widths.resize(c + 1, 0.0);
        }
        self.widths[c] = self.widths[c].max(w);
    }
}

/// Ligne de texte d'une case.
struct Row {
    base: f32,
    runs: Vec<Run>,
    align: Align,
    /// Paragraphe d'une seule ligne.
    alone: bool,
}

fn with_marker(p: &Para) -> Vec<Run> {
    let Some(m) = &p.marker else { return p.runs.clone() };
    let mut out = m.runs.clone();
    if let Some(r) = out.last_mut() {
        r.text = format!("{} ", r.text.trim_end());
    }
    out.extend(p.runs.iter().cloned());
    out
}

fn paras<'a>(items: &'a [Item], out: &mut Vec<&'a Para>) {
    for i in items {
        match i {
            Item::Para(p) => out.push(p),
            Item::Table(t) => t.cells.iter().for_each(|c| paras(&c.items, out)),
            Item::Picture(_) => {}
        }
    }
}

fn rows_of(c: &Cell) -> Vec<Row> {
    let mut list = Vec::new();
    paras(&c.items, &mut list);
    let mut out = Vec::new();
    for p in list {
        if p.rows.len() < 2 {
            out.push(Row { base: p.base, runs: with_marker(p), align: p.align, alone: true });
            continue;
        }
        // Le découpage en lignes ne garde que le style du début.
        let Some(style) = p.runs.first().map(|r| r.style.clone()) else { continue };
        out.extend(p.rows.iter().map(|(base, text)| Row { base: *base, runs: vec![Run { text: text.clone(), style: style.clone() }], align: p.align, alone: false }));
    }
    out.retain(|r| r.runs.iter().any(|x| !x.text.trim().is_empty()));
    out
}

fn text_of(c: &Cell) -> String {
    let mut list = Vec::new();
    paras(&c.items, &mut list);
    list.iter().map(|p| plain(&p.runs)).collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cadre ou mise en page plutôt que tableau : son contenu est lu à la suite.
fn frame(t: &Table) -> bool {
    t.xs.len() <= 2 || t.cells.iter().any(|c| c.items.iter().any(|i| matches!(i, Item::Table(n) if n.xs.len() > 2 && n.ys.len() > 2)))
}

/// Contenu d'une page, du haut vers le bas, colonne après colonne ; cadres ouverts, images laissées.
fn stream(items: &[Item], out: &mut Vec<Item>) {
    for i in items {
        match i {
            Item::Para(p) if p.runs.iter().any(|r| !r.text.trim().is_empty()) => out.push(i.clone()),
            Item::Table(t) if frame(t) => {
                let mut cells: Vec<&Cell> = t.cells.iter().collect();
                cells.sort_by_key(|c| (c.row, c.col));
                cells.iter().for_each(|c| stream(&c.items, out));
            }
            Item::Table(t) if t.cells.iter().any(|c| !text_of(c).is_empty()) => out.push(i.clone()),
            _ => {}
        }
    }
}

struct Writer<'a> {
    faces: &'a [Face],
    habits: Habits,
    /// Faux : tout reste en texte.
    convert: bool,
    looks: Pool<Look>,
    texts: Pool<String>,
    base: Look,
    uses: usize,
    numbers: usize,
    chars: usize,
}

impl Writer<'_> {
    fn value(&self, s: &str, amounts: bool) -> Option<(f64, String)> {
        let h = self.habits;
        date(s, h.day_first).or_else(|| number(s, h.decimal, amounts))
    }

    /// Écrit une case. `look` : son fond et ses bords.
    fn put(&mut self, sheet: &mut Sheet, (r, c): (usize, usize), runs: &[Run], align: Align, at: &Look, wrap: bool) {
        let runs = trimmed(runs, self.faces);
        let mut look = Look { amounts: false, ..at.clone() };
        let amounts = at.amounts;
        look.wrap = wrap;
        look.align = match align {
            Align::Center => Some("center"),
            Align::Right => Some("right"),
            _ => None,
        };
        let text = plain(&runs);
        let Some(main) = runs.iter().max_by_key(|r| r.text.chars().count()) else {
            let id = self.looks.id(&look);
            sheet.row(r).push((c, Value::Empty, id));
            return;
        };
        look.font = Font::of(main, self.faces);
        // Un exposant est un renvoi de note : « 120¹ » n'est pas 1201.
        let found = if runs.iter().all(|r| r.style.raise == 0) { self.value(&text, amounts) } else { None };
        let size = f64::from(look.font.size) as f32 / 2.0;
        self.chars += text.chars().filter(|c| !c.is_whitespace()).count();
        // Laissé en texte, un montant se range à droite, comme les autres de sa colonne.
        if !self.convert && look.align.is_none() && found.as_ref().is_some_and(|f| !f.1.contains('y')) {
            look.align = Some("right");
        }
        if let Some((v, format)) = found.filter(|_| self.convert) {
            look.wrap = false;
            // Un nombre se range à droite sans qu'on le dise.
            look.align = match look.align {
                Some("center") => Some("center"),
                // Une date rangée à gauche y reste : à droite, elle toucherait la colonne suivante.
                None if format.contains('y') => Some("left"),
                _ => None,
            };
            look.format = format;
            self.numbers += 1;
            // Une colonne trop étroite montrerait « #### ».
            sheet.widen(c, (text.chars().count() as f32 + 2.0) * size / 10.5 * if look.font.bold { 1.1 } else { 1.0 });
            let id = self.looks.id(&look);
            sheet.row(r).push((c, Value::Number(v), id));
            return;
        }
        if let Some(Target::Uri(u)) = runs.iter().find_map(|r| r.style.link.as_ref())
            && ["http://", "https://", "mailto:"].iter().any(|s| u.to_ascii_lowercase().starts_with(s))
            && u.len() < 2000
        {
            sheet.links.push((r, c, u.clone()));
        }
        let fonts: Vec<Font> = runs.iter().map(|r| Font::of(r, self.faces)).collect();
        let xml = if fonts.iter().all(|f| *f == fonts[0]) {
            format!("<t xml:space=\"preserve\">{}</t>", literal(&text))
        } else {
            runs.iter().zip(&fonts).map(|(r, f)| format!("<r><rPr>{}</rPr><t xml:space=\"preserve\">{}</t></r>", f.xml("rFont"), literal(&r.text))).collect()
        };
        self.uses += 1;
        let (text, look) = (self.texts.id(&xml), self.looks.id(&look));
        sheet.row(r).push((c, Value::Text(text), look));
    }

    /// Réunit des cases ; toutes prennent le style de la première, pour les bords.
    fn merge(&mut self, sheet: &mut Sheet, [r, c, rows, cols]: [usize; 4]) {
        let Some(style) = sheet.rows.get(r).and_then(|x| x.iter().find(|x| x.0 == c)).map(|x| x.2) else { return };
        // Excel refuse un classeur où deux réunions se chevauchent.
        if sheet.merges.iter().any(|m| m[0] < r + rows && r <= m[2] && m[1] < c + cols && c <= m[3]) {
            return;
        }
        for y in r..r + rows {
            for x in c..c + cols {
                if (y, x) != (r, c) {
                    sheet.row(y).push((x, Value::Empty, style));
                }
            }
        }
        sheet.merges.push([r, c, r + rows - 1, c + cols - 1]);
    }

    /// Lignes de base des rangées que cette rangée de cases contient vraiment : une facture sans filets
    /// entre ses lignes n'a qu'une grande case par colonne.
    fn lines_in(&self, t: &Table, r: usize) -> Vec<f32> {
        let rows: Vec<Vec<Row>> = t.cells.iter().filter(|c| c.row == r && c.rows == 1).map(rows_of).filter(|v| v.len() > 1).collect();
        if rows.len() < 2 || t.cells.iter().any(|c| c.rows > 1 && c.row <= r && r < c.row + c.rows) {
            return Vec::new();
        }
        let dash = |s: &str| matches!(s.trim(), "-" | "–" | "—");
        let figure = |x: &Row| {
            let s = plain(&x.runs);
            dash(&s) || number(&s, self.habits.decimal, false).is_some()
        };
        let bases = |v: &Vec<Row>| v.iter().map(|x| x.base).collect::<Vec<_>>();
        // Une colonne de nombres dit où commence chaque rangée.
        if let Some(v) = rows.iter().filter(|v| v.iter().all(figure)).max_by_key(|v| v.len()) {
            return bases(v);
        }
        let same = |v: &Vec<Row>| v.len() == rows[0].len() && v.iter().zip(&rows[0]).all(|(a, b)| a.alone && (a.base - b.base).abs() < 1.5);
        if rows[0].len() > 2 && rows.iter().all(same) { bases(&rows[0]) } else { Vec::new() }
    }

    /// Écrit un tableau à partir de la ligne `at` ; rend la ligne suivante. `again` : c'est la suite d'un
    /// autre, dont autant de rangées de titre sont répétées.
    fn table(&mut self, sheet: &mut Sheet, t: &Table, at: usize, again: Option<usize>) -> usize {
        let (skip, more) = (again.unwrap_or(0), again.is_some());
        for (c, w) in t.xs.windows(2).enumerate() {
            sheet.widen(c, ((w[1] - w[0]) / 5.0).clamp(1.5, 90.0));
        }
        let n = t.ys.len() - 1;
        let lines: Vec<Vec<f32>> = (0..n).map(|r| self.lines_in(t, r)).collect();
        let mut starts = vec![at];
        for (r, l) in lines.iter().enumerate() {
            starts.push(starts[r] + if r < skip { 0 } else { l.len().max(1) });
        }
        // Colonnes où au moins un nombre est écrit par milliers ou avec des décimales.
        let decimal = self.habits.decimal;
        let figures: Vec<bool> = (0..t.xs.len() - 1)
            .map(|k| t.cells.iter().filter(|c| c.col == k && c.cols == 1).flat_map(rows_of).any(|r| number(&plain(&r.runs), decimal, false).is_some_and(|n| n.1.contains([',', '.']))))
            .collect();
        for c in &t.cells {
            if c.row < skip {
                continue;
            }
            let last = (c.row + c.rows).min(n);
            let look = Look { fill: c.fill, edges: [edge(&c.borders[0]), edge(&c.borders[1]), edge(&c.borders[2]), edge(&c.borders[3])], amounts: figures[c.col], ..self.base.clone() };
            let (from, parts) = (starts[c.row], lines[c.row].len());
            let content = rows_of(c);
            if parts > 1 && c.rows == 1 {
                let cuts = shared(&content.iter().map(|x| x.base).collect::<Vec<_>>(), &lines[c.row]);
                for k in 0..parts {
                    let x = &content[cuts[k]..cuts[k + 1]];
                    let mut look = look.clone();
                    if k > 0 {
                        look.edges[0] = None;
                    }
                    if k + 1 < parts {
                        look.edges[2] = None;
                    }
                    let runs = strung(x.iter().map(|x| x.runs.clone()), " ");
                    self.put(sheet, (from + k, c.col), &runs, x.first().map_or(Align::Left, |x| x.align), &look, true);
                    if c.cols > 1 {
                        self.merge(sheet, [from + k, c.col, 1, c.cols]);
                    }
                }
                continue;
            }
            let mut list = Vec::new();
            paras(&c.items, &mut list);
            let runs = strung(list.iter().map(|p| with_marker(p)), "\n");
            self.put(sheet, (from, c.col), &runs, list.first().map_or(Align::Left, |p| p.align), &look, true);
            let tall = starts[last] - from;
            if c.cols > 1 || tall > 1 {
                self.merge(sheet, [from, c.col, tall.max(1), c.cols]);
                // Excel n'ajuste pas seul la hauteur des cases réunies.
                if tall <= 1 && content.len() > 1 {
                    let h = content.iter().map(|r| r.runs[0].style.size * 1.3).sum::<f32>() + 3.0;
                    let x = sheet.heights.entry(from).or_default();
                    *x = x.max(h.min(400.0));
                }
            }
        }
        // Une suite de tableau n'en est pas un de plus.
        sheet.tables += usize::from(!more);
        starts[n].max(at)
    }

    /// Écrit un paragraphe, ses parts séparées par des tabulations dans des colonnes différentes.
    fn para(&mut self, sheet: &mut Sheet, p: &Para, r: usize, wrap: bool) -> usize {
        let mut parts: Vec<Vec<Run>> = vec![Vec::new()];
        for run in with_marker(p) {
            for (k, piece) in run.text.split('\t').enumerate() {
                if k > 0 {
                    parts.push(Vec::new());
                }
                if !piece.is_empty() {
                    parts.last_mut().unwrap().push(Run { text: piece.into(), style: run.style.clone() });
                }
            }
        }
        let base = self.base.clone();
        let several = parts.len() > 1;
        for (c, x) in parts.iter().enumerate().filter(|(_, x)| !x.is_empty()) {
            let align = if several { Align::Left } else { p.align };
            let align = if wrap { align } else { Align::Left };
            self.put(sheet, (r, c), x, align, &base, wrap && !several);
        }
        r + 1
    }
}

/// Lignes de texte (`bases`) entre les rangées qui commencent à `starts` : les coupes, une de plus que de
/// rangées. Entre deux rangées, la coupe est au plus grand blanc ; à égalité, au dernier.
fn shared(bases: &[f32], starts: &[f32]) -> Vec<usize> {
    let mut cuts = vec![0];
    for w in starts.windows(2) {
        let mut best = (f32::MIN, cuts[cuts.len() - 1]);
        for j in best.1..=bases.len() {
            let (p, q) = (j.checked_sub(1).map(|i| bases[i]), bases.get(j).copied());
            if p.is_some_and(|p| p > w[1] - 2.5) || q.is_some_and(|q| q < w[0] + 2.5) {
                continue;
            }
            let gap = q.unwrap_or(w[1]) - p.unwrap_or(w[0]);
            if gap > best.0 - 1.0 {
                best = (gap.max(best.0), j);
            }
        }
        cuts.push(best.1);
    }
    cuts.push(bases.len());
    cuts
}

/// Texte littéral d'une chaîne partagée : « _x0041_ » y serait lu comme un code.
fn literal(s: &str) -> String {
    let x = escape_lines(s);
    if !x.contains("_x") {
        return x;
    }
    let mut out = String::new();
    let mut rest = x.as_str();
    while let Some(i) = rest.find("_x") {
        out += &rest[..i];
        let code = rest.as_bytes().get(i + 2..i + 7).is_some_and(|b| b[..4].iter().all(u8::is_ascii_hexdigit) && b[4] == b'_');
        out += if code { "_x005F_x" } else { "_x" };
        rest = &rest[i + 2..];
    }
    out + rest
}

/// `escape` retire les caractères de contrôle, retours à la ligne compris : ici ils comptent.
fn escape_lines(s: &str) -> String {
    s.split('\n').map(escape).collect::<Vec<_>>().join("\n")
}

/// Textes mis bout à bout.
fn strung(list: impl Iterator<Item = Vec<Run>>, between: &str) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for runs in list.filter(|r| !r.is_empty()) {
        if let Some(l) = out.last_mut() {
            l.text = l.text.trim_end().to_string() + between;
        }
        out.extend(runs);
    }
    out
}

/// Sans blancs autour, tabulations en espaces, capitales écrites, longueur admise par Excel.
fn trimmed(runs: &[Run], faces: &[Face]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut room = MAX_TEXT;
    for r in runs {
        let mut text = r.text.replace('\t', " ");
        if faces[r.style.face].caps {
            text = text.to_uppercase();
        }
        if out.is_empty() {
            text = text.trim_start().to_string();
        }
        // Excel compte en unités UTF-16.
        let mut kept = String::new();
        for c in text.chars() {
            if c.len_utf16() > room {
                break;
            }
            room -= c.len_utf16();
            kept.push(c);
        }
        if !kept.is_empty() {
            out.push(Run { text: kept, style: r.style.clone() });
        }
    }
    // Points de conduite, du libellé à son montant.
    let all = plain(&out);
    let kept = all.trim_end_matches([' ', '\u{a0}', '.', '…']);
    let tail = &all[kept.len()..];
    let mut extra = if !kept.is_empty() && (tail.matches('.').count() > 3 || tail.matches('…').count() > 1) { tail.len() } else { 0 };
    while let Some(l) = out.last_mut() {
        let cut = extra.min(l.text.len());
        extra -= cut;
        l.text.truncate(l.text.len() - cut);
        l.text.truncate(l.text.trim_end().len());
        if !l.text.is_empty() {
            break;
        }
        out.pop();
    }
    out
}

/// Suite d'un tableau coupé par un saut de page : mêmes colonnes. Rend les rangées de titre répétées.
fn follows(a: &Table, b: &Table) -> Option<usize> {
    let same = a.xs.len() == b.xs.len() && a.xs.windows(2).zip(b.xs.windows(2)).all(|(p, q)| ((p[1] - p[0]) - (q[1] - q[0])).abs() < 6.0);
    if !same {
        return None;
    }
    let row = |t: &Table, r: usize| {
        let mut v: Vec<(usize, usize, usize, String)> = t.cells.iter().filter(|c| c.row == r).map(|c| (c.col, c.cols, c.rows, text_of(c))).collect();
        v.sort();
        v
    };
    let most = a.ys.len().min(b.ys.len()) - 1;
    Some((0..most).take_while(|r| row(a, *r) == row(b, *r)).count())
}

/// Nom de feuille admis par Excel, différent des autres.
fn named(name: &str, taken: &[Sheet]) -> String {
    let clean: String = name.chars().map(|c| if "[]:*?/\\".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let clean = clean.trim().trim_matches('\'').trim();
    let clean = if clean.is_empty() { "1" } else { clean };
    let cut = |n: usize| clean.chars().take(n).collect::<String>().trim_end().to_string();
    let used = |n: &str| taken.iter().any(|s| s.name.to_lowercase() == n.to_lowercase());
    let mut out = cut(31);
    let mut k = 2;
    while used(&out) {
        let tail = format!(" ({k})");
        out = cut(31 - tail.len()) + &tail;
        k += 1;
    }
    out
}

fn cell_name(r: usize, c: usize) -> String {
    let mut n = c + 1;
    let mut letters = Vec::new();
    while n > 0 {
        letters.push(b'A' + ((n - 1) % 26) as u8);
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{}", String::from_utf8(letters).unwrap_or_default(), r + 1)
}

/* ---------------------------------------------------------------- classeur */

fn sheet_xml(s: &mut Sheet, first: bool) -> String {
    let mut x = format!("{HEAD}<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr><sheetViews><sheetView{} workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>", if first { " tabSelected=\"1\"" } else { "" });
    if !s.widths.is_empty() {
        x += "<cols>";
        for (i, w) in s.widths.iter().enumerate() {
            let _ = write!(x, "<col min=\"{0}\" max=\"{0}\" width=\"{1:.2}\" customWidth=\"1\"/>", i + 1, if *w > 0.0 { w.min(255.0) } else { 9.14 });
        }
        x += "</cols>";
    }
    x += "<sheetData>";
    for (r, row) in s.rows.iter_mut().enumerate() {
        if row.is_empty() {
            continue;
        }
        // Deux fois la même case : celle qui dit quelque chose l'emporte.
        row.sort_by_key(|c| (c.0, matches!(c.1, Value::Empty)));
        row.dedup_by_key(|c| c.0);
        let _ = write!(x, "<row r=\"{}\"", r + 1);
        if let Some(h) = s.heights.get(&r) {
            let _ = write!(x, " ht=\"{h:.2}\" customHeight=\"1\"");
        }
        x += ">";
        for (c, v, style) in row.iter() {
            let at = cell_name(r, *c);
            let _ = match v {
                Value::Empty => write!(x, "<c r=\"{at}\" s=\"{style}\"/>"),
                Value::Text(t) => write!(x, "<c r=\"{at}\" s=\"{style}\" t=\"s\"><v>{t}</v></c>"),
                Value::Number(n) => write!(x, "<c r=\"{at}\" s=\"{style}\"><v>{n}</v></c>"),
            };
        }
        x += "</row>";
    }
    x += "</sheetData>";
    if !s.merges.is_empty() {
        let _ = write!(x, "<mergeCells count=\"{}\">", s.merges.len());
        for [a, b, c, d] in &s.merges {
            let _ = write!(x, "<mergeCell ref=\"{}:{}\"/>", cell_name(*a, *b), cell_name(*c, *d));
        }
        x += "</mergeCells>";
    }
    if !s.links.is_empty() {
        x += "<hyperlinks>";
        for (i, (r, c, _)) in s.links.iter().enumerate() {
            let _ = write!(x, "<hyperlink ref=\"{}\" r:id=\"rId{}\"/>", cell_name(*r, *c), i + 1);
        }
        x += "</hyperlinks>";
    }
    let _ = write!(x, "<pageMargins left=\"0.5\" right=\"0.5\" top=\"0.6\" bottom=\"0.6\" header=\"0.3\" footer=\"0.3\"/><pageSetup orientation=\"{}\" fitToHeight=\"0\"/></worksheet>", if s.landscape { "landscape" } else { "portrait" });
    x
}

fn styles_xml(looks: &[Look]) -> String {
    let mut fonts: Pool<Font> = Pool::new(vec![looks[0].font.clone()]);
    let mut fills: Pool<Option<[u8; 3]>> = Pool::new(vec![None]);
    let mut borders: Pool<[Edge; 4]> = Pool::new(vec![[None; 4]]);
    let mut formats: Pool<String> = Pool::new(vec![String::new()]);
    let mut xfs = String::new();
    for l in looks {
        let (f, b, n) = (fonts.id(&l.font), borders.id(&l.edges), formats.id(&l.format));
        // Le motif 1 est réservé par Excel.
        let fill = match fills.id(&l.fill) {
            0 => 0,
            i => i + 1,
        };
        let n = if n == 0 { 0 } else { 163 + n };
        let _ = write!(xfs, "<xf numFmtId=\"{n}\" fontId=\"{f}\" fillId=\"{fill}\" borderId=\"{b}\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\"><alignment{} vertical=\"top\"{}/></xf>", l.align.map(|a| format!(" horizontal=\"{a}\"")).unwrap_or_default(), if l.wrap { " wrapText=\"1\"" } else { "" });
    }
    let mut x = format!("{HEAD}<styleSheet xmlns=\"{MAIN}\">");
    if formats.list.len() > 1 {
        let _ = write!(x, "<numFmts count=\"{}\">", formats.list.len() - 1);
        for (i, f) in formats.list.iter().enumerate().skip(1) {
            let _ = write!(x, "<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 163 + i, escape(f));
        }
        x += "</numFmts>";
    }
    let _ = write!(x, "<fonts count=\"{}\">", fonts.list.len());
    for f in &fonts.list {
        let _ = write!(x, "<font>{}</font>", f.xml("name"));
    }
    let _ = write!(x, "</fonts><fills count=\"{}\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>", fills.list.len() + 1);
    for f in fills.list.iter().flatten() {
        let _ = write!(x, "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{}\"/><bgColor indexed=\"64\"/></patternFill></fill>", hex(*f));
    }
    let _ = write!(x, "</fills><borders count=\"{}\">", borders.list.len());
    for [top, left, bottom, right] in &borders.list {
        x += "<border>";
        for (tag, e) in [("left", left), ("right", right), ("top", top), ("bottom", bottom)] {
            let _ = match e {
                Some((s, c)) => write!(x, "<{tag} style=\"{s}\"><color rgb=\"FF{}\"/></{tag}>", hex(*c)),
                None => write!(x, "<{tag}/>"),
            };
        }
        x += "<diagonal/></border>";
    }
    let _ = write!(x, "</borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"{}\">{xfs}</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>", looks.len());
    x
}

fn rels(list: &[(String, String, bool)]) -> String {
    let mut x = format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for (i, (kind, target, outside)) in list.iter().enumerate() {
        let _ = write!(x, "<Relationship Id=\"rId{}\" Type=\"{kind}\" Target=\"{}\"{}/>", i + 1, escape(target), if *outside { " TargetMode=\"External\"" } else { "" });
    }
    x + "</Relationships>"
}

/// Contenu de chaque page ; en-têtes et pieds répétés à part, sauf pour une feuille par page.
fn contents(pages: &mut [Page], layout: Layout) -> Vec<Vec<Item>> {
    let around = if layout == Layout::Page { Vec::new() } else { edges(pages) };
    let mut out: Vec<Vec<Item>> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        let mut items = Vec::new();
        // Un en-tête et un pied suffisent pour tout le document, sans les numéros de page.
        let repeated = |k: usize, items: &mut Vec<Item>| {
            let mut found = Vec::new();
            stream(around.get(i).map_or(&[], |a| &a.0[k].items), &mut found);
            found.retain(|x| !matches!(x, Item::Para(p) if !plain(&p.runs).contains(char::is_alphabetic)));
            items.append(&mut found);
        };
        if i == 0 {
            repeated(0, &mut items);
        }
        p.bands.iter().flat_map(|b| &b.cols).for_each(|c| stream(&c.2, &mut items));
        if i + 1 == pages.len() {
            repeated(1, &mut items);
        }
        out.push(items);
    }
    out
}

fn write(e: &mut Export, title: &str, o: &SheetOptions) -> Result<Vec<u8>> {
    let mut pages = std::mem::take(&mut e.pages);
    let shapes: Vec<(i32, bool)> = pages.iter().map(|p| (p.index, p.width > p.height)).collect();
    let content = contents(&mut pages, o.layout);
    if e.faces.is_empty() {
        e.faces.push(Face { family: "Calibri".into(), bold: false, italic: false, caps: false, above: 0.95, height: 1.22, rise: 0.78, scale: 1.0, advances: Default::default() });
    }

    let mut said: Vec<String> = Vec::new();
    for i in content.iter().flatten() {
        match i {
            Item::Para(p) => said.extend(plain(&p.runs).split('\t').map(str::to_string)),
            Item::Table(t) => said.extend(t.cells.iter().flat_map(rows_of).map(|r| plain(&r.runs))),
            Item::Picture(_) => {}
        }
    }
    let guess = habits(said.iter().map(String::as_str), o.day_first);
    let habits = match o.numbers {
        Numbers::Text | Numbers::Auto => guess,
        Numbers::Comma => Habits { decimal: ',', ..guess },
        Numbers::Point => Habits { decimal: '.', ..guess },
    };
    let base = Look { font: Font { name: "Calibri".into(), size: 22, bold: false, italic: false, underline: false, strike: false, raise: 0, color: [0; 3] }, fill: None, edges: [None; 4], align: None, wrap: false, format: String::new(), amounts: false };
    let mut w = Writer { faces: &e.faces, habits, convert: o.numbers != Numbers::Text, looks: Pool::new(vec![base.clone()]), texts: Pool::new(Vec::new()), base, uses: 0, numbers: 0, chars: 0 };

    let mut sheets: Vec<Sheet> = Vec::new();
    // Sans tableau, une feuille par tableau serait vide : une par page.
    let real = |t: &Table| t.xs.len() > 2 && (t.ys.len() > 2 || !w.lines_in(t, 0).is_empty());
    let any = content.iter().flatten().any(|i| matches!(i, Item::Table(t) if real(t)));
    let layout = if o.layout == Layout::Table && !any { Layout::Page } else { o.layout };
    if layout == Layout::Table {
        let mut last: Option<(usize, &Table, usize)> = None;
        for (pi, items) in content.iter().enumerate() {
            for (k, i) in items.iter().enumerate() {
                let Item::Table(t) = i else { continue };
                // Suite du tableau de la page d'avant, s'il n'y a rien entre les deux.
                let before = last.filter(|(at, ..)| k == 0 && *at + 1 == pi && matches!(content[*at].last(), Some(Item::Table(_))));
                if let Some((_, a, row)) = before
                    && let Some(skip) = follows(a, t)
                    && let Some(s) = sheets.last_mut()
                {
                    let row = w.table(s, t, row, Some(skip));
                    last = Some((pi, a, row));
                    continue;
                }
                last = None;
                let small = t.xs.len() <= 2 || t.ys.len() <= 2 && w.lines_in(t, 0).is_empty();
                if small {
                    continue;
                }
                let mut s = Sheet { name: named(&format!("{} {}", o.table_name, sheets.len() + 1), &sheets), landscape: shapes[pi].1, ..Default::default() };
                let row = w.table(&mut s, t, 0, None);
                sheets.push(s);
                last = Some((pi, t, row));
            }
        }
    } else {
        let mut row = 0;
        let mut last: Option<&Table> = None;
        for (pi, items) in content.iter().enumerate() {
            if layout == Layout::Page || sheets.is_empty() {
                let name = if layout == Layout::Page { format!("{} {}", o.page_name, shapes[pi].0 + 1) } else { title.to_string() };
                sheets.push(Sheet { name: named(&name, &sheets), landscape: shapes[pi].1, ..Default::default() });
                (row, last) = (0, None);
            }
            let s = sheets.last_mut().unwrap();
            let wrap = if layout == Layout::Page { !items.iter().any(|i| matches!(i, Item::Table(_))) } else { !content.iter().flatten().any(|i| matches!(i, Item::Table(_))) };
            if wrap {
                s.widen(0, TEXT_WIDTH);
            }
            for (k, i) in items.iter().enumerate() {
                match i {
                    Item::Table(t) => {
                        if let Some(a) = last.filter(|_| k == 0)
                            && let Some(skip) = follows(a, t)
                        {
                            row = w.table(s, t, row, Some(skip));
                            continue;
                        }
                        row = w.table(s, t, row + usize::from(row > 0), None);
                        last = Some(t);
                    }
                    Item::Para(p) => {
                        // Une ligne vide après un tableau, et entre deux pages.
                        row += usize::from(row > 0 && (last.is_some() || k == 0));
                        row = w.para(s, p, row, wrap);
                        last = None;
                    }
                    Item::Picture(_) => {}
                }
            }
        }
    }
    if sheets.is_empty() {
        sheets.push(Sheet { name: named(title, &[]), ..Default::default() });
    }
    if sheets.iter().any(|s| s.rows.len() > MAX_ROWS) {
        anyhow::bail!("too_many_rows");
    }
    (e.report.chars, e.report.tables, e.report.sheets, e.report.numbers) = (w.chars, sheets.iter().map(|s| s.tables).sum(), sheets.len(), w.numbers);
    e.report.pictures = 0;
    e.report.by_table = layout == Layout::Table;

    let kinds = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let mut types = format!("{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{kinds}.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"{kinds}.styles+xml\"/><Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"{kinds}.sharedStrings+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>");
    let mut book = format!("{HEAD}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><bookViews><workbookView/></bookViews><sheets>");
    let mut parts: Vec<(String, String, bool)> = Vec::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (i, s) in sheets.iter_mut().enumerate() {
        let n = i + 1;
        let _ = write!(types, "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"{kinds}.worksheet+xml\"/>");
        let _ = write!(book, "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", escape(&s.name));
        parts.push((format!("{REL}/worksheet"), format!("worksheets/sheet{n}.xml"), false));
        files.push((format!("xl/worksheets/sheet{n}.xml"), sheet_xml(s, i == 0).into_bytes()));
        if !s.links.is_empty() {
            let list: Vec<_> = s.links.iter().map(|l| (format!("{REL}/hyperlink"), l.2.clone(), true)).collect();
            files.push((format!("xl/worksheets/_rels/sheet{n}.xml.rels"), rels(&list).into_bytes()));
        }
    }
    types += "</Types>";
    book += "</sheets></workbook>";
    parts.push((format!("{REL}/styles"), "styles.xml".into(), false));
    parts.push((format!("{REL}/sharedStrings"), "sharedStrings.xml".into(), false));
    let texts: String = w.texts.list.iter().map(|t| format!("<si>{t}</si>")).collect();
    let root = [(format!("{REL}/officeDocument"), "xl/workbook.xml".to_string(), false), ("http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties".into(), "docProps/core.xml".into(), false)];
    let mut all = vec![
        ("[Content_Types].xml".to_string(), types.into_bytes()),
        ("_rels/.rels".into(), rels(&root).into_bytes()),
        ("docProps/core.xml".into(), format!("{HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>", escape(title)).into_bytes()),
        ("xl/workbook.xml".into(), book.into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), rels(&parts).into_bytes()),
        ("xl/styles.xml".into(), styles_xml(&w.looks.list).into_bytes()),
        ("xl/sharedStrings.xml".into(), format!("{HEAD}<sst xmlns=\"{MAIN}\" count=\"{}\" uniqueCount=\"{}\">{texts}</sst>", w.uses, w.texts.list.len()).into_bytes()),
    ];
    all.append(&mut files);
    zipped(&all)
}

impl Export {
    /// Écrit le classeur Excel.
    pub fn finish_sheets(mut self, title: &str, target: &Path, options: &SheetOptions) -> Result<Report> {
        let bytes = write(&mut self, title, options)?;
        // Un classeur vide ne servirait à rien : pages numérisées ou faites de dessins.
        if self.report.chars == 0 {
            anyhow::bail!("no_text");
        }
        crate::atomic_write(target, |f| {
            use std::io::Write;
            f.write_all(&bytes)?;
            Ok(())
        })?;
        self.report.bytes = bytes.len() as u64;
        Ok(self.report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_their_look() {
        let n = |s: &str, d: char| number(s, d, false).map(|(v, f)| (v, f.replace('"', "'")));
        let is = |s: &str, d: char, v: f64, f: &str| assert_eq!(n(s, d), Some((v, f.to_string())), "{s}");
        is("2026", ',', 2026.0, "0");
        is("1 234,50", ',', 1234.5, "#,##0.00");
        is("1\u{202f}234\u{a0}€", ',', 1234.0, "#,##0' €'");
        is("$1,234.50", '.', 1234.5, "'$'#,##0.00");
        is("-12,5 %", ',', -0.125, "0.0' '%");
        is("−3,2%", ',', -0.032, "0.0%");
        is("(1 200,00)", ',', -1200.0, "#,##0.00;(#,##0.00)");
        is("(6) %", ',', -0.06, "0' '%;(0)' '%");
        is("(6 %)", ',', -0.06, "0' '%;(0' '%)");
        is("$ (1,250)", '.', -1250.0, "'$ '#,##0;('$ '#,##0)");
        assert_eq!(number("(470)", ',', true), Some((-470.0, "0;(0)".into())));
        is("+4", ',', 4.0, "+0;-0");
        is("1.234.567,8", ',', 1234567.8, "#,##0.0");
        is("0,1", ',', 0.1, "0.0");
        is("12'500.75", '.', 12500.75, "#,##0.00");
        for (s, d) in [("01000", ','), ("06 12 34 56 78", ','), ("(3)", ','), ("12.5", ','), ("1,234", ','), ("", ','), ("-", ','), ("12 345 67", ','), ("1234567890123456", ','), ("3 à 5", ','), ("12a", ','), ("1,2,3", '.'), ("€", ','), ("%", ',')] {
            if s == "1,234" {
                // Virgule décimale déclarée : trois décimales.
                assert_eq!(n(s, d), Some((1.234, "0.000".into())));
            } else {
                assert_eq!(n(s, d), None, "{s}");
            }
        }
    }

    #[test]
    fn dates_are_real_dates_or_stay_text() {
        assert_eq!(date("25/12/2026", Some(true)), Some((46381.0, "dd\\/mm\\/yyyy".into())));
        assert_eq!(date("12/25/2026", Some(false)), Some((46381.0, "mm\\/dd\\/yyyy".into())));
        assert_eq!(date("2026-12-25", None), Some((46381.0, "yyyy\\-mm\\-dd".into())));
        assert_eq!(date("1.3.2000", None), Some((36586.0, "d\\.m\\.yyyy".into())));
        assert_eq!(date("29/02/24", Some(true)), Some((45351.0, "dd\\/mm\\/yy".into())));
        assert_eq!(date("01/01/1901", Some(true)).unwrap().0, 367.0);
        for s in ["29/02/2026", "03/04/2026", "1.2.26", "12/2026", "1/2/3", "32/01/2026", "05-06-07"] {
            let known = if s == "03/04/2026" { None } else { Some(true) };
            assert_eq!(date(s, known), None, "{s}");
        }
    }

    #[test]
    fn the_document_says_how_it_writes_numbers() {
        let h = |t: &[&str], fr: bool| habits(t.iter().copied(), fr);
        assert_eq!(h(&["1,234", "1,234.50"], true).decimal, '.');
        assert_eq!(h(&["1.234", "12,5"], false).decimal, ',');
        assert_eq!(h(&["1,234,567"], true).decimal, '.');
        assert_eq!((h(&["1,234"], true).decimal, h(&["1,234"], false).decimal), (',', '.'));
        // Une date à points n'est pas un nombre.
        assert_eq!(h(&["12.03.2026", "5,5"], false).decimal, ',');
        assert_eq!(h(&["12/25/2026", "01/02/2026"], true).day_first, Some(false));
        assert_eq!(h(&["01/02/2026"], true).day_first, Some(true));
        assert_eq!(h(&["01/02/2026"], false).day_first, None);
        assert_eq!(h(&["25/12/2026", "12/25/2026"], true).day_first, None);
    }

    #[test]
    fn lines_go_to_their_row() {
        let starts = [100.0, 121.0, 155.0];
        // Nombres en face du milieu, puis en face de la première ligne.
        assert_eq!(shared(&[93.5, 106.5, 121.0, 148.5, 161.5], &starts), [0, 2, 3, 5]);
        assert_eq!(shared(&[100.0, 121.0, 134.0, 155.0, 168.0, 181.0], &starts), [0, 1, 3, 6]);
        // Cases vides ; lignes sans blanc entre les rangées.
        assert_eq!(shared(&[121.0], &starts), [0, 0, 1, 1]);
        assert_eq!(shared(&[], &starts), [0, 0, 0, 0]);
        assert_eq!(shared(&[10.0, 20.0, 30.0, 40.0], &[10.0, 30.0, 40.0]), [0, 2, 3, 4]);
    }

    #[test]
    fn names_of_cells_and_sheets() {
        assert_eq!([cell_name(0, 0), cell_name(9, 25), cell_name(0, 26), cell_name(1, 701), cell_name(1, 702)], ["A1", "Z10", "AA1", "ZZ2", "AAA2"]);
        let taken = [Sheet { name: "Page 1".into(), ..Default::default() }];
        assert_eq!(named("page 1", &taken), "page 1 (2)");
        assert_eq!(named("a/b:[c]*?", &taken), "a b  c");
        assert_eq!(named(&"x".repeat(50), &taken).len(), 31);
        assert_eq!(literal("_x0041_ & _x"), "_x005F_x0041_ &amp; _x");
    }
}
