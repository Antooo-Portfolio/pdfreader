//! Lecture d'une page par ses balises (ISO 32000-2 §14.7 et 14.8) : ordre de lecture voulu par
//! l'auteur, titres, paragraphes, listes, tableaux et descriptions d'images. Sert aux lecteurs
//! d'écran et à la lecture à voix haute.
//!
//! PDFium donne l'arbre de la page (seuls les éléments qui y ont du contenu) et, pour chaque
//! lettre, l'objet qui la dessine : le numéro de contenu marqué (MCID) fait le lien entre les deux.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use pdfium_render::prelude::*;

use crate::{Frame, raw_bindings};

/// Un élément de la page, dans l'ordre de lecture. Une feuille porte `text` ou `alt`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct ReadNode {
    /// "text", "p", "h", "list", "item", "table", "row", "cell", "header" ou "figure".
    pub role: &'static str,
    #[serde(skip_serializing_if = "is_zero")]
    pub level: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Description d'une image ou d'une formule.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alt: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub lang: String,
    /// Case de tableau : colonnes et lignes couvertes (0 = une seule).
    #[serde(skip_serializing_if = "is_zero")]
    pub cols: u8,
    #[serde(skip_serializing_if = "is_zero")]
    pub rows: u8,
    /// Titre d'une ligne et non d'une colonne.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub of_row: bool,
    /// Place dans la page : x, y depuis le haut, largeur, hauteur, en points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rect: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kids: Vec<ReadNode>,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Reading {
    /// Langue du document ("" si elle n'est pas dite).
    pub lang: String,
    pub nodes: Vec<ReadNode>,
}

/// Bornes contre les arbres piégés.
const MAX_DEPTH: usize = 64;
const MAX_NODES: usize = 50_000;

/// Une chaîne UTF-16 rendue par PDFium (longueur en octets, zéro final compris).
fn wide(get: impl Fn(*mut std::ffi::c_void, std::ffi::c_ulong) -> std::ffi::c_ulong) -> String {
    let n = get(std::ptr::null_mut(), 0) as usize;
    if !(4..=1 << 20).contains(&n) {
        return String::new();
    }
    let mut buf = vec![0u16; n / 2];
    get(buf.as_mut_ptr().cast(), n as _);
    String::from_utf16_lossy(&buf).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()
}

/// À quoi appartient un morceau de texte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    Mcid(i32),
    /// Hors contenu : en-têtes, pieds de page, filigranes, décor.
    Artifact,
    None,
}

/// Morceau de texte continu d'un même propriétaire, sur une seule ligne.
struct Run {
    text: String,
    rect: Option<[f32; 4]>,
}

fn union(a: Option<[f32; 4]>, b: Option<[f32; 4]>) -> Option<[f32; 4]> {
    let (Some(a), Some(b)) = (a, b) else { return a.or(b) };
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    Some([x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y])
}

/// Ajoute une ligne à un texte : une espace entre deux lignes, sauf après un trait d'union.
/// PDFium rend la césure de fin de ligne par U+0002 : elle disparaît, le mot est recollé.
fn push_line(out: &mut String, more: &str) {
    let more = more.trim_start();
    if more.is_empty() {
        return;
    }
    let end = out.trim_end().len();
    out.truncate(end);
    if out.ends_with(['\u{2}', '\u{ad}']) {
        out.pop();
        // « États-/Unis », « c'est-à-/dire » : ici le trait fait partie du mot.
        let word = out.rsplit(char::is_whitespace).next().unwrap_or("");
        if word.contains('-') || !more.starts_with(char::is_lowercase) {
            out.push('-');
        }
    } else if !out.is_empty() && !(out.ends_with('-') && out.chars().rev().nth(1).is_some_and(char::is_alphanumeric)) {
        out.push(' ');
    }
    out.push_str(more);
}

/// Propriétaire de chaque objet de la page, formulaires XObject compris.
fn owners(page: &PdfPage) -> (HashMap<FPDF_PAGEOBJECT, Owner>, HashMap<i32, [f32; 4]>) {
    let b = raw_bindings();
    let frame = Frame::of(page);
    let mut drawn: HashMap<i32, [f32; 4]> = HashMap::new();
    /// Un formulaire et ce dont son contenu hérite.
    type Forms = Vec<(FPDF_PAGEOBJECT, Owner, usize)>;
    let own = |o: FPDF_PAGEOBJECT| -> Owner {
        let id = unsafe { b.FPDFPageObj_GetMarkedContentID(o) };
        let n = unsafe { b.FPDFPageObj_CountMarks(o) }.max(0);
        let artifact = (0..n).any(|i| {
            let m = unsafe { b.FPDFPageObj_GetMark(o, i as _) };
            let mut buf = [0u16; 32];
            let mut len = 0;
            let ok = unsafe { b.FPDFPageObjMark_GetName(m, buf.as_mut_ptr().cast(), 64, &mut len) } != 0;
            let name = String::from_utf16_lossy(&buf[..(len as usize / 2).min(32)]);
            // Nos en-têtes et filigranes sont du décor, comme un artéfact.
            ok && matches!(name.trim_end_matches('\0'), "Artifact" | "PDFReaderStamp")
        });
        if artifact {
            Owner::Artifact
        } else if id >= 0 {
            Owner::Mcid(id)
        } else {
            Owner::None
        }
    };
    let mut out = HashMap::new();
    let mut forms: Forms = Vec::new();
    let is_form = |o| unsafe { b.FPDFPageObj_GetType(o) } == FPDF_PAGEOBJ_FORM as i32;
    let mut used: HashSet<i32> = HashSet::new();
    for i in 0..unsafe { b.FPDFPage_CountObjects(page.raw_handle()) } {
        let o = unsafe { b.FPDFPage_GetObject(page.raw_handle(), i) };
        let w = own(o);
        if let Owner::Mcid(id) = w {
            used.insert(id);
            let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
            if unsafe { b.FPDFPageObj_GetType(o) } != FPDF_PAGEOBJ_TEXT as i32
                && unsafe { b.FPDFPageObj_GetBounds(o, &mut l, &mut bt, &mut r, &mut t) } != 0
            {
                let new = Some(frame.rect_to_top(l, bt, r, t));
                drawn.extend(union(drawn.get(&id).copied(), new).map(|u| (id, u)));
            }
        }
        if is_form(o) {
            forms.push((o, w, 0));
        }
        out.insert(o, w);
    }
    // Un formulaire a ses propres numéros. PDFium ne dit pas duquel il s'agit : ils ne sont
    // retenus que s'ils ne se confondent ni avec ceux de la page, ni avec ceux d'un autre.
    let mut inner: HashMap<i32, FPDF_PAGEOBJECT> = HashMap::new();
    while let Some((form, from, depth)) = forms.pop() {
        for i in 0..unsafe { b.FPDFFormObj_CountObjects(form) } {
            let o = unsafe { b.FPDFFormObj_GetObject(form, i as _) };
            let w = match (from, own(o)) {
                (Owner::None, Owner::Mcid(id)) if used.contains(&id) || *inner.entry(id).or_insert(form) != form => Owner::None,
                (Owner::None, w) => w,
                (from, _) => from,
            };
            if depth < 16 && is_form(o) {
                forms.push((o, w, depth + 1));
            }
            out.insert(o, w);
        }
    }
    (out, drawn)
}

struct Content {
    runs: HashMap<i32, Vec<Run>>,
    /// Texte ni balisé ni déclaré comme décor, avant puis après le premier texte balisé.
    before: Vec<Run>,
    after: Vec<Run>,
    tagged: usize,
    loose: usize,
}

fn content(page: &PdfPage, owners: &HashMap<FPDF_PAGEOBJECT, Owner>) -> Result<Content> {
    let b = raw_bindings();
    let frame = Frame::of(page);
    let text = page.text().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut c = Content { runs: HashMap::new(), before: Vec::new(), after: Vec::new(), tagged: 0, loose: 0 };
    let mut cur = Owner::None;
    // Vrai quand la lettre suivante commence une ligne.
    let mut fresh = true;
    for ch in text.chars().iter() {
        let Some(l) = ch.unicode_char() else { continue };
        if l == '\r' || l == '\n' {
            fresh = true;
            continue;
        }
        let obj = unsafe { b.FPDFText_GetTextObject(text.text_page_handle(), ch.index() as i32) };
        // Les espaces ajoutées par PDFium n'ont pas d'objet : elles suivent la lettre d'avant.
        let who = if obj.is_null() { cur } else { owners.get(&obj).copied().unwrap_or(Owner::None) };
        if l.is_whitespace() {
            if !fresh && who == cur && let Some(r) = last(&mut c, cur) {
                r.text.push(' ');
            }
            continue;
        }
        // Partie masquée d'une page rognée.
        if ch.loose_bounds().is_ok_and(|r| !frame.shows(r.left().value, r.bottom().value, r.right().value, r.top().value)) {
            continue;
        }
        let visible = !l.is_control();
        match who {
            Owner::Mcid(_) if visible => c.tagged += 1,
            Owner::None if visible => c.loose += 1,
            _ => {}
        }
        let rect = ch.loose_bounds().ok().map(|r| frame.rect_to_top(r.left().value, r.bottom().value, r.right().value, r.top().value));
        if who == Owner::Artifact {
            cur = who;
            fresh = false;
            continue;
        }
        if fresh || who != cur || last(&mut c, who).is_none() {
            let run = Run { text: String::new(), rect: None };
            match who {
                Owner::Mcid(id) => c.runs.entry(id).or_default().push(run),
                _ if c.runs.is_empty() => c.before.push(run),
                _ => c.after.push(run),
            }
            cur = who;
            fresh = false;
        }
        if let Some(r) = last(&mut c, who) {
            r.text.push(l);
            r.rect = union(r.rect, rect);
        }
    }
    Ok(c)
}

fn last(c: &mut Content, who: Owner) -> Option<&mut Run> {
    match who {
        Owner::Mcid(id) => c.runs.get_mut(&id)?.last_mut(),
        Owner::None if c.runs.is_empty() => c.before.last_mut(),
        Owner::None => c.after.last_mut(),
        Owner::Artifact => None,
    }
}

/// Même langue, à la région près (« fr » et « fr-FR »).
fn same_language(a: &str, b: &str) -> bool {
    let base = |s: &str| s.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    base(a) == base(b)
}

struct Walk<'a> {
    runs: &'a mut HashMap<i32, Vec<Run>>,
    /// Place des objets autres que du texte, par numéro de contenu.
    drawn: &'a HashMap<i32, [f32; 4]>,
    budget: usize,
    /// Dernière ligne lue : deux morceaux d'une même ligne se collent sans espace.
    end: Option<[f32; 4]>,
}

/// Deux morceaux voisins sur la même ligne (« mot en gras » au milieu d'une phrase) ?
fn joined(a: Option<[f32; 4]>, b: Option<[f32; 4]>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    let shared = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    shared > a[3].min(b[3]) * 0.5 && (b[0] - (a[0] + a[2])).abs() < a[3].max(b[3]) * 0.2
}

fn role_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "P" | "Title" | "Caption" | "Note" | "FENote" | "BibEntry" | "Code" => "p",
        "H" | "H1" | "H2" | "H3" | "H4" | "H5" | "H6" => "h",
        "L" | "TOC" | "Index" => "list",
        "LI" | "TOCI" => "item",
        "Table" => "table",
        "TR" => "row",
        "TD" => "cell",
        "TH" => "header",
        "Figure" | "Formula" => "figure",
        _ => return None,
    })
}

/// Groupes sans rôle propre, qui séparent tout de même leur contenu de ce qui les entoure.
fn is_group(kind: &str) -> bool {
    matches!(kind, "Document" | "DocumentFragment" | "Part" | "Art" | "Sect" | "Div" | "BlockQuote" | "Aside" | "THead" | "TBody" | "TFoot")
}

impl Walk<'_> {
    /// Ajoute le texte d'un contenu marqué à la suite des enfants déjà lus.
    fn text(&mut self, id: i32, out: &mut Vec<ReadNode>) {
        for r in self.runs.remove(&id).unwrap_or_default() {
            if r.text.trim().is_empty() {
                continue;
            }
            let glue = joined(self.end, r.rect);
            self.end = r.rect;
            match out.last_mut().filter(|n| n.role == "text") {
                Some(n) => {
                    if glue {
                        n.text.push_str(&r.text);
                    } else {
                        push_line(&mut n.text, &r.text);
                    }
                    n.rect = union(n.rect, r.rect);
                }
                None => out.push(ReadNode { role: "text", text: r.text, rect: r.rect, ..Default::default() }),
            }
        }
    }

    /// `said` est la langue déjà annoncée par ce qui entoure, `lang` celle de l'élément parent :
    /// elles diffèrent quand un simple groupe change de langue.
    fn element(&mut self, e: FPDF_STRUCTELEMENT, depth: usize, said: &str, lang: &str, out: &mut Vec<ReadNode>) {
        if e.is_null() || depth > MAX_DEPTH || self.budget == 0 {
            return;
        }
        self.budget -= 1;
        let b = raw_bindings();
        let kind = wide(|p, n| unsafe { b.FPDF_StructElement_GetType(e, p.cast(), n) });
        let own_lang = wide(|p, n| unsafe { b.FPDF_StructElement_GetLang(e, p.cast(), n) });
        let here = if own_lang.is_empty() { lang } else { own_lang.as_str() };
        let role = role_of(&kind);
        // Un élément dans le fil de la phrase, ou un groupe : ses enfants vont chez son parent.
        // Une langue différente fait tout de même un morceau à part.
        let foreign = !same_language(here, said);
        if is_group(&kind) {
            self.block(e, depth, said, here, out);
            return;
        }
        if role.is_none() && !foreign {
            self.kids(e, depth, said, here, out);
            return;
        }
        let mut n = ReadNode { role: role.unwrap_or("text"), ..Default::default() };
        if foreign {
            n.lang = here.to_string();
        }
        self.kids(e, depth, here, here, &mut n.kids);
        match n.role {
            "figure" => {
                n.alt = wide(|p, l| unsafe { b.FPDF_StructElement_GetAltText(e, p.cast(), l) });
                if n.alt.is_empty() {
                    n.alt = wide(|p, l| unsafe { b.FPDF_StructElement_GetActualText(e, p.cast(), l) });
                }
                if n.alt.is_empty() {
                    // Sans description, seul le texte éventuel de l'image se lit.
                    out.append(&mut n.kids);
                    return;
                }
                n.rect = n.kids.iter().fold(self.picture(e), |r, k| union(r, k.rect));
                n.kids.clear();
            }
            "h" => {
                n.level = kind[1..].parse().unwrap_or(2);
            }
            "cell" | "header" => {
                n.cols = number(e, "ColSpan");
                n.rows = number(e, "RowSpan");
                n.of_row = n.role == "header" && word(e, "Scope") == "Row";
            }
            _ => {}
        }
        flatten(&mut n);
        // Une case vide compte : sans elle, les colonnes suivantes seraient décalées.
        if !n.kids.is_empty() || !n.text.is_empty() || !n.alt.is_empty() || matches!(n.role, "cell" | "header") {
            out.push(n);
        }
        self.end = None;
    }

    /// Enfants d'un groupe : ce qui s'y trouve sans paragraphe en forme un.
    fn block(&mut self, e: FPDF_STRUCTELEMENT, depth: usize, said: &str, lang: &str, out: &mut Vec<ReadNode>) {
        let mut kids = Vec::new();
        self.end = None;
        self.kids(e, depth, said, lang, &mut kids);
        for k in &mut kids {
            if k.role == "text" {
                k.role = "p";
                if k.lang.is_empty() && !same_language(lang, said) {
                    k.lang = lang.to_string();
                }
            }
        }
        out.append(&mut kids);
        self.end = None;
    }

    /// Place des dessins d'une image : objets de la page portant ses numéros de contenu.
    fn picture(&self, e: FPDF_STRUCTELEMENT) -> Option<[f32; 4]> {
        let b = raw_bindings();
        (0..unsafe { b.FPDF_StructElement_CountChildren(e) }.min(1000))
            .map(|i| unsafe { b.FPDF_StructElement_GetChildMarkedContentID(e, i) })
            .fold(None, |r, id| union(r, self.drawn.get(&id).copied()))
    }

    fn kids(&mut self, e: FPDF_STRUCTELEMENT, depth: usize, said: &str, lang: &str, out: &mut Vec<ReadNode>) {
        let b = raw_bindings();
        for i in 0..unsafe { b.FPDF_StructElement_CountChildren(e) }.min(MAX_NODES as i32) {
            let child = unsafe { b.FPDF_StructElement_GetChildAtIndex(e, i) };
            if child.is_null() {
                let id = unsafe { b.FPDF_StructElement_GetChildMarkedContentID(e, i) };
                if id >= 0 {
                    self.text(id, out);
                }
            } else {
                self.element(child, depth + 1, said, lang, out);
            }
        }
    }
}

/// Un bloc dont le contenu n'est que du texte le porte lui-même ; de même pour une case ou un
/// point de liste fait d'un seul paragraphe, puce comprise.
fn flatten(n: &mut ReadNode) {
    if matches!(n.role, "item" | "cell" | "header") && n.kids.iter().filter(|k| k.role == "p" && k.lang.is_empty()).count() == 1 {
        let mut one: Vec<ReadNode> = Vec::new();
        for k in n.kids.drain(..) {
            let plain = k.role == "text" || (k.role == "p" && k.kids.is_empty());
            match one.last_mut() {
                Some(l) if plain && k.lang.is_empty() && l.role == "text" && l.lang.is_empty() => {
                    push_line(&mut l.text, &k.text);
                    l.rect = union(l.rect, k.rect);
                }
                _ if plain => one.push(ReadNode { role: "text", ..k }),
                _ => one.push(k),
            }
        }
        n.kids = one;
    }
    if n.role == "item"
        && let Some(f) = n.kids.first_mut().filter(|f| f.role == "text")
    {
        f.text = bullet(&f.text);
    }
    if n.kids.len() == 1 && n.kids[0].role == "text" && n.kids[0].kids.is_empty() {
        let k = n.kids.remove(0);
        if !k.lang.is_empty() {
            n.lang = k.lang;
        }
        n.text = k.text.trim().to_string();
        n.rect = k.rect;
    } else if !n.kids.is_empty() && n.kids.iter().all(|k| k.role == "text") {
        // Phrase en plusieurs langues : elle garde une seule place.
        n.rect = n.kids.iter().fold(None, |r, k| union(r, k.rect));
    }
}

/// Les puces de Word sont des signes privés d'une police de symboles : un lecteur d'écran les
/// épellerait. Une vraie puce les remplace.
fn bullet(t: &str) -> String {
    let private = |c: char| ('\u{e000}'..='\u{f8ff}').contains(&c);
    match t.trim_start().strip_prefix(private) {
        Some(rest) => format!("• {}", rest.trim_start()),
        None => t.to_string(),
    }
}

/// Lit un attribut d'un élément (colonnes couvertes, portée d'un titre…).
fn attribute<T>(e: FPDF_STRUCTELEMENT, name: &str, read: impl Fn(FPDF_STRUCTELEMENT_ATTR_VALUE) -> Option<T>) -> Option<T> {
    let b = raw_bindings();
    (0..unsafe { b.FPDF_StructElement_GetAttributeCount(e) }.min(64)).find_map(|i| {
        let a = unsafe { b.FPDF_StructElement_GetAttributeAtIndex(e, i) };
        if a.is_null() {
            return None;
        }
        let v = unsafe { b.FPDF_StructElement_Attr_GetValue(a, name) };
        if v.is_null() { None } else { read(v) }
    })
}

fn number(e: FPDF_STRUCTELEMENT, name: &str) -> u8 {
    let v = attribute(e, name, |v| {
        let mut n = 0f32;
        (unsafe { raw_bindings().FPDF_StructElement_Attr_GetNumberValue(v, &mut n) } != 0).then_some(n)
    });
    v.filter(|n| *n > 1.0 && *n < 256.0).map_or(0, |n| n as u8)
}

fn word(e: FPDF_STRUCTELEMENT, name: &str) -> String {
    attribute(e, name, |v| {
        let mut buf = [0u16; 32];
        let mut len = 0;
        let ok = unsafe { raw_bindings().FPDF_StructElement_Attr_GetStringValue(v, buf.as_mut_ptr().cast(), 64, &mut len) } != 0;
        ok.then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).min(32)]).trim_end_matches('\0').to_string())
    })
    .unwrap_or_default()
}

/// Une liste ne contient que des points, un tableau que des lignes, une ligne que des cases : le
/// reste (légende, titre de liste…) en sort, sinon la structure annoncée serait fausse.
fn tidy(nodes: Vec<ReadNode>) -> Vec<ReadNode> {
    let mut out = Vec::new();
    for mut n in nodes {
        n.kids = tidy(std::mem::take(&mut n.kids));
        let wanted: &[&str] = match n.role {
            "list" => &["item"],
            "table" => &["row"],
            "row" => &["cell", "header"],
            _ => {
                out.push(n);
                continue;
            }
        };
        let mut kept: Vec<ReadNode> = Vec::new();
        let mut after = Vec::new();
        for mut k in std::mem::take(&mut n.kids) {
            if wanted.contains(&k.role) {
                kept.push(k);
            } else if n.role == "list" && k.role == "list" && let Some(item) = kept.last_mut() {
                // Liste posée dans une liste sans point pour la porter : elle rejoint le précédent.
                if !item.text.is_empty() {
                    let text = std::mem::take(&mut item.text);
                    item.kids.insert(0, ReadNode { role: "text", text, rect: item.rect.take(), ..Default::default() });
                }
                item.kids.push(k);
            } else {
                if k.role == "text" {
                    k.role = "p";
                }
                if kept.is_empty() { out.push(k) } else { after.push(k) }
            }
        }
        n.kids = kept;
        if !n.kids.is_empty() {
            out.push(n);
        }
        out.append(&mut after);
    }
    out
}

/// Points, lignes ou cases restés sans liste ni tableau : de simples paragraphes.
fn orphans(nodes: &mut [ReadNode], parent: &str) {
    for n in nodes {
        let ok = match n.role {
            "item" => parent == "list",
            "row" => parent == "table",
            "cell" | "header" => parent == "row",
            "text" => !parent.is_empty(),
            _ => true,
        };
        if !ok {
            n.role = "p";
        }
        let role = n.role;
        orphans(&mut n.kids, role);
    }
}

/// Lecture balisée de la page, ou `None` si la page n'est pas balisée, ou trop peu pour s'y fier.
pub fn read(doc: &PdfDocument, page: &PdfPage) -> Result<Option<Reading>> {
    let b = raw_bindings();
    let tree = unsafe { b.FPDF_StructTree_GetForPage(page.raw_handle()) };
    if tree.is_null() {
        return Ok(None);
    }
    let r = read_tree(doc, page, tree);
    unsafe { b.FPDF_StructTree_Close(tree) };
    r
}

fn read_tree(doc: &PdfDocument, page: &PdfPage, tree: FPDF_STRUCTTREE) -> Result<Option<Reading>> {
    let b = raw_bindings();
    let count = unsafe { b.FPDF_StructTree_CountChildren(tree) };
    if (0..count).all(|i| unsafe { b.FPDF_StructTree_GetChildAtIndex(tree, i) }.is_null()) {
        return Ok(None);
    }
    let (owners, drawn) = owners(page);
    let mut c = content(page, &owners)?;
    let lang = wide(|p, n| unsafe { b.FPDFCatalog_GetLanguage(doc.raw_handle(), p.cast(), n) });
    let mut nodes = Vec::new();
    let mut w = Walk { runs: &mut c.runs, drawn: &drawn, budget: MAX_NODES, end: None };
    for i in 0..count {
        w.element(unsafe { b.FPDF_StructTree_GetChildAtIndex(tree, i) }, 0, &lang, &lang, &mut nodes);
        w.end = None;
    }
    // Contenu marqué que l'arbre n'appelle pas : il compte comme du texte sans balise.
    let mut lost: Vec<(i32, Vec<Run>)> = c.runs.drain().collect();
    lost.sort_by_key(|(id, _)| *id);
    let missed: usize = lost.iter().flat_map(|(_, r)| r).map(|r| r.text.chars().filter(|c| !c.is_whitespace()).count()).sum();
    let (tagged, loose) = (c.tagged - missed.min(c.tagged), c.loose + missed);
    if loose > tagged || (tagged == 0 && nodes.is_empty()) {
        return Ok(None);
    }
    // Rien ne se perd : le texte sans balise est lu avant ou après le reste.
    let plain = |runs: Vec<Run>| runs.into_iter().filter(|r| !r.text.trim().is_empty()).map(|r| ReadNode { role: "p", text: r.text.trim().to_string(), rect: r.rect, ..Default::default() });
    let mut all: Vec<ReadNode> = plain(c.before).collect();
    let mut nodes = tidy(nodes);
    orphans(&mut nodes, "");
    all.append(&mut nodes);
    all.extend(plain(lost.into_iter().flat_map(|(_, r)| r).collect()));
    all.extend(plain(c.after));
    clean(&mut all);
    Ok(Some(Reading { lang, nodes: all }))
}

/// Dernier passage sur les textes : espaces doublées et signes de contrôle.
fn clean(nodes: &mut [ReadNode]) {
    for n in nodes {
        if !n.text.is_empty() {
            let t: String = n.text.chars().filter(|c| !matches!(c, '\u{2}' | '\u{ad}' | '\u{fffe}')).collect();
            n.text = t.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        clean(&mut n.kids);
    }
}
