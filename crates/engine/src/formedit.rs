//! Phase 2, « Champs de formulaire » : créer, placer, régler, ordonner et supprimer des champs
//! AcroForm.
//!
//! PDFium sait remplir un champ mais pas en créer : le dictionnaire du champ, sa place dans
//! /AcroForm et son apparence vide sont écrits avec lopdf dans une copie en clair, que l'hôte relit
//! (comme les liens). L'apparence d'un champ qui a une valeur est refaite par PDFium lui-même
//! ([`Edited::refill`]) : police, alignement et rotation sont alors ceux de la saisie normale.
//!
//! Un champ est désigné par le rang de son widget dans /Annots, comme dans [`crate::fill::fields`].

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary, text_string};
use serde::{Deserialize, Serialize};

use crate::Frame;
use crate::barcode::{self, Barcode, Problem, Style, Unread};
use crate::detect::Found;
use crate::fill::FieldInput;
use crate::surgery::dict_at;

// Drapeaux de champ (ISO 32000-2, tableaux 227, 228, 230, 231).
const READONLY: i64 = 1;
const REQUIRED: i64 = 1 << 1;
const MULTILINE: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
const NO_TOGGLE_OFF: i64 = 1 << 14;
const RADIO: i64 = 1 << 15;
const PUSHBUTTON: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const EDITABLE: i64 = 1 << 18;
const COMB: i64 = 1 << 24;

/// Côté minimal d'un champ, en points.
const MIN: f32 = 4.0;
/// Préfixe du nom (/NM) des widgets créés ici : leur apparence peut être refaite sans rien perdre.
const OURS: &[u8] = b"PDFReader-field-";
/// Contour des champs créés (gris moyen, un point).
const BORDER: [f32; 3] = [0.45, 0.45, 0.45];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Text,
    Checkbox,
    Radio,
    Combo,
    List,
    Signature,
    /// Texte dessiné en code-barres, calculé à partir des autres champs.
    Barcode,
}

/// Réglages d'un champ. Ceux qui ne concernent pas son type sont ignorés à l'écriture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldProps {
    pub field: FieldKind,
    /// Nom technique complet (« adresse.ville ») : unique dans le document.
    pub name: String,
    /// Nom lisible (/TU), lu par les lecteurs d'écran et montré en bulle.
    pub label: String,
    pub required: bool,
    pub read_only: bool,
    pub multiline: bool,
    pub password: bool,
    /// Cases régulières (une par caractère) ; demande `max_len`.
    pub comb: bool,
    /// Nombre maximal de caractères (0 : sans limite).
    pub max_len: u32,
    /// Taille du texte en points (0 : automatique).
    pub font_size: f32,
    /// 0 : à gauche, 1 : centré, 2 : à droite.
    pub align: i64,
    /// Choix d'une liste, dans l'ordre.
    pub options: Vec<String>,
    /// Liste déroulante où l'on peut aussi taper un autre texte.
    pub editable: bool,
    /// Valeur d'une case cochée ou d'un bouton radio choisi.
    pub export: String,
    pub border: bool,
    /// Réglages d'un code-barres.
    #[serde(default)]
    pub barcode: Option<Barcode>,
}

/// Opération sur les champs d'une page. `rect` : [x, y, largeur, hauteur] en points depuis le haut à
/// gauche de la page affichée.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FormOp {
    /// `base` : début du nom proposé (« Texte » donne « Texte 1 ») ; `choice` : début du nom des
    /// choix (« Option » donne « Option 1 »).
    Add { field: FieldKind, rect: [f32; 4], base: String, choice: String },
    Place { items: Vec<(i32, [f32; 4])> },
    Update { index: i32, props: FieldProps },
    /// Copie juste au-dessous ; pour un bouton radio : un choix de plus dans le même groupe.
    Duplicate { index: i32 },
    Delete { indexes: Vec<i32> },
    /// Ordre de tabulation : tous les champs de la page, du premier au dernier.
    Order { indexes: Vec<i32> },
}

/// Document modifié.
#[derive(Debug)]
pub struct Edited {
    pub bytes: Vec<u8>,
    /// Rangs (nouveaux) des champs touchés.
    pub selected: Vec<i32>,
    /// Valeurs à saisir de nouveau, une fois le document relu, pour refaire leur apparence.
    pub refill: Vec<(i32, FieldInput)>,
    /// Codes-barres redessinés qui ne se liront pas.
    pub unread: Vec<Unread>,
}

/* ------------------------------------------------------------------ lecture */

pub(crate) fn number(o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(f) => Some(*f),
        _ => None,
    }
}

pub(crate) fn text(doc: &Document, o: &Object) -> String {
    let o = doc.dereference(o).map_or(o, |(_, o)| o);
    lopdf::decode_text_string(o).unwrap_or_else(|_| o.as_name().map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default())
}

pub(crate) fn is_widget(d: &Dictionary) -> bool {
    d.get(b"Subtype").and_then(|n| n.as_name()).is_ok_and(|n| n == b"Widget")
}

/// Valeur d'une clé, héritée au besoin des champs parents.
pub(crate) fn inherited(doc: &Document, id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut at = Some(id);
    for _ in 0..32 {
        let d = doc.get_dictionary(at?).ok()?;
        if let Ok(v) = d.get(key) {
            return doc.dereference(v).ok().map(|(_, o)| o.clone());
        }
        at = d.get(b"Parent").and_then(|p| p.as_reference()).ok();
    }
    None
}

/// Champ (dictionnaire qui porte le nom) auquel appartient un widget.
pub(crate) fn field_of(doc: &Document, widget: ObjectId) -> ObjectId {
    let mut at = widget;
    for _ in 0..32 {
        let Ok(d) = doc.get_dictionary(at) else { break };
        if d.has(b"T") {
            return at;
        }
        let Ok(p) = d.get(b"Parent").and_then(|p| p.as_reference()) else { break };
        at = p;
    }
    widget
}

pub(crate) fn full_name(doc: &Document, field: ObjectId) -> String {
    let mut parts = Vec::new();
    let mut at = Some(field);
    for _ in 0..32 {
        let Some(d) = at.and_then(|a| doc.get_dictionary(a).ok()) else { break };
        if let Ok(t) = d.get(b"T") {
            parts.push(text(doc, t));
        }
        at = d.get(b"Parent").and_then(|p| p.as_reference()).ok();
    }
    parts.reverse();
    parts.join(".")
}

fn kids(doc: &Document, id: ObjectId) -> Vec<ObjectId> {
    let Some(Object::Array(a)) = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Kids").ok()).and_then(|k| doc.dereference(k).ok()).map(|(_, o)| o) else { return Vec::new() };
    a.iter().filter_map(|k| k.as_reference().ok()).collect()
}

/// Widgets d'un champ : lui-même, ou ses enfants sans nom.
pub(crate) fn widgets_of(doc: &Document, field: ObjectId) -> Vec<ObjectId> {
    let list: Vec<ObjectId> = kids(doc, field).into_iter().filter(|k| doc.get_dictionary(*k).is_ok_and(|d| !d.has(b"T"))).collect();
    if list.is_empty() { vec![field] } else { list }
}

fn flags(doc: &Document, id: ObjectId) -> i64 {
    inherited(doc, id, b"Ff").and_then(|f| f.as_i64().ok()).unwrap_or(0)
}

pub(crate) fn kind_of(doc: &Document, id: ObjectId) -> Option<FieldKind> {
    let ff = flags(doc, id);
    match inherited(doc, id, b"FT")?.as_name().ok()? {
        b"Tx" if inherited(doc, id, b"PMD").is_some() => Some(FieldKind::Barcode),
        b"Tx" => Some(FieldKind::Text),
        b"Btn" if ff & PUSHBUTTON != 0 => None,
        b"Btn" if ff & RADIO != 0 => Some(FieldKind::Radio),
        b"Btn" => Some(FieldKind::Checkbox),
        b"Ch" if ff & COMBO != 0 => Some(FieldKind::Combo),
        b"Ch" => Some(FieldKind::List),
        b"Sig" => Some(FieldKind::Signature),
        _ => None,
    }
}

/// Noms des champs du document. Les widgets que /AcroForm ne cite pas comptent aussi : PDFium les
/// rattache au formulaire.
pub(crate) fn names(doc: &Document) -> HashMap<String, ObjectId> {
    let mut out = HashMap::new();
    let mut seen = HashSet::new();
    let acro = doc.catalog().ok().and_then(|c| dict_at(doc, c.get(b"AcroForm").ok()));
    let top = acro.and_then(|f| f.get(b"Fields").ok().and_then(|a| doc.dereference(a).ok()).and_then(|(_, a)| a.as_array().ok().cloned())).unwrap_or_default();
    let mut todo: Vec<ObjectId> = top.iter().filter_map(|o| o.as_reference().ok()).collect();
    for page in doc.get_pages().into_values() {
        todo.extend(annots(doc, page).0.iter().filter_map(|a| a.as_reference().ok()).filter(|a| doc.get_dictionary(*a).is_ok_and(is_widget)).map(|a| field_of(doc, a)));
    }
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        if doc.get_dictionary(id).is_ok_and(|d| d.has(b"T")) {
            out.insert(full_name(doc, id), id);
        }
        todo.extend(kids(doc, id));
    }
    out
}

/// /Annots de la page, avec l'objet qui les porte (la page, ou le tableau référencé).
pub(crate) fn annots(doc: &Document, page: ObjectId) -> (Vec<Object>, Option<ObjectId>) {
    match doc.get_dictionary(page).ok().and_then(|d| d.get(b"Annots").ok()) {
        Some(Object::Array(a)) => (a.clone(), None),
        Some(Object::Reference(r)) => (doc.get_object(*r).ok().and_then(|o| o.as_array().ok().cloned()).unwrap_or_default(), Some(*r)),
        _ => (Vec::new(), None),
    }
}

pub(crate) fn set_annots(doc: &mut Document, page: ObjectId, list: Vec<Object>, holder: Option<ObjectId>) -> Result<()> {
    match holder {
        Some(r) => {
            doc.objects.insert(r, Object::Array(list));
        }
        None => doc.get_dictionary_mut(page)?.set("Annots", Object::Array(list)),
    }
    Ok(())
}

/// Nom de l'état « coché » d'une case ou d'un bouton radio.
fn on_state(doc: &Document, widget: ObjectId) -> Option<Vec<u8>> {
    let ap = dict_at(doc, doc.get_dictionary(widget).ok()?.get(b"AP").ok())?;
    let n = dict_at(doc, ap.get(b"N").ok())?;
    n.iter().map(|(k, _)| k.clone()).find(|k| k != b"Off")
}

/// Nom d'état ↔ texte. Les lecteurs lisent ces noms en encodage PDF, pas en UTF-8 : seuls les
/// caractères latins courants (codes identiques à Latin-1) y sont écrits.
fn state_text(name: &[u8]) -> String {
    text(&Document::new(), &Object::String(name.to_vec(), StringFormat::Literal))
}
fn state_name(s: &str) -> Result<Vec<u8>> {
    let s = s.trim();
    if s.is_empty() || s == "Off" || s.chars().count() > 120 {
        bail!("bad_export");
    }
    s.chars().map(|c| matches!(c as u32, 0x20..=0x7E | 0xA1..=0xAC | 0xAE..=0xFF).then_some(c as u8).context("bad_export")).collect()
}

/// Rang d'un widget parmi ceux de son champ.
fn rank(doc: &Document, field: ObjectId, widget: ObjectId) -> usize {
    widgets_of(doc, field).iter().position(|w| *w == widget).unwrap_or(0)
}

/// Libellés et valeurs des choix d'une liste.
fn options(doc: &Document, id: ObjectId) -> Vec<(String, Object)> {
    let Some(Object::Array(a)) = inherited(doc, id, b"Opt") else { return Vec::new() };
    a.iter()
        .map(|o| {
            let o = doc.dereference(o).map_or(o, |(_, o)| o);
            let label = o.as_array().ok().and_then(|p| p.get(1)).unwrap_or(o);
            (text(doc, label), o.clone())
        })
        .collect()
}

/// Taille du texte dans une apparence par défaut (« /Helv 12 Tf 0 g »).
fn da_size(da: &str) -> f32 {
    let t: Vec<&str> = da.split_whitespace().collect();
    t.iter().position(|x| *x == "Tf").and_then(|i| t.get(i.checked_sub(1)?)?.parse().ok()).unwrap_or(0.0)
}

fn da_of(doc: &Document, widget: ObjectId) -> String {
    let own = inherited(doc, widget, b"DA");
    let form = || doc.catalog().ok().and_then(|c| dict_at(doc, c.get(b"AcroForm").ok())).and_then(|f| f.get(b"DA").ok().cloned());
    own.or_else(form).and_then(|o| o.as_str().map(|s| String::from_utf8_lossy(s).into_owned()).ok()).unwrap_or_else(|| "/Helv 0 Tf 0 g".into())
}

pub(crate) fn border_of(doc: &Document, widget: ObjectId) -> Option<([f32; 3], f32)> {
    let d = doc.get_dictionary(widget).ok()?;
    let c = dict_at(doc, d.get(b"MK").ok())?.get(b"BC").ok()?.as_array().ok()?.iter().filter_map(number).collect::<Vec<_>>();
    let width = dict_at(doc, d.get(b"BS").ok()).and_then(|b| b.get(b"W").ok().and_then(number)).unwrap_or(1.0);
    let rgb = color(&c)?;
    (width > 0.0).then_some((rgb, width))
}

/// Couleur (1, 3 ou 4 composantes) en RVB ; aucune composante : transparent.
pub(crate) fn color(c: &[f32]) -> Option<[f32; 3]> {
    match c {
        [g] => Some([*g; 3]),
        [r, g, b] => Some([*r, *g, *b]),
        [c, m, y, k] => Some([(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)]),
        _ => None,
    }
}

fn props_of(doc: &Document, widget: ObjectId) -> Option<FieldProps> {
    let field = kind_of(doc, widget)?;
    let node = field_of(doc, widget);
    let ff = flags(doc, widget);
    let export = match inherited(doc, widget, b"Opt") {
        Some(Object::Array(a)) if matches!(field, FieldKind::Checkbox | FieldKind::Radio) => a.get(rank(doc, node, widget)).map(|o| text(doc, o)),
        _ => None,
    };
    Some(FieldProps {
        field,
        name: full_name(doc, node),
        label: inherited(doc, widget, b"TU").map(|t| text(doc, &t)).unwrap_or_default(),
        required: ff & REQUIRED != 0,
        read_only: ff & READONLY != 0,
        multiline: field == FieldKind::Text && ff & MULTILINE != 0,
        password: field == FieldKind::Text && ff & PASSWORD != 0,
        comb: field == FieldKind::Text && ff & COMB != 0,
        max_len: inherited(doc, widget, b"MaxLen").and_then(|m| m.as_i64().ok()).and_then(|m| u32::try_from(m).ok()).unwrap_or(0),
        font_size: da_size(&da_of(doc, widget)),
        align: inherited(doc, widget, b"Q").and_then(|q| q.as_i64().ok()).filter(|q| (0..=2).contains(q)).unwrap_or(0),
        options: if matches!(field, FieldKind::Combo | FieldKind::List) { options(doc, widget).into_iter().map(|o| o.0).collect() } else { Vec::new() },
        editable: field == FieldKind::Combo && ff & EDITABLE != 0,
        export: export.or_else(|| on_state(doc, widget).map(|n| state_text(&n))).unwrap_or_default(),
        border: border_of(doc, widget).is_some(),
        barcode: (field == FieldKind::Barcode).then(|| Barcode { available: codable(doc), ..barcode::settings(doc, widget) }),
    })
}

/// Champs dont un code-barres peut porter la valeur, dans l'ordre des pages.
fn codable(doc: &Document) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for page in doc.get_pages().into_values() {
        for w in annots(doc, page).0.iter().filter_map(|a| a.as_reference().ok()).filter(|a| doc.get_dictionary(*a).is_ok_and(is_widget)) {
            if kind_of(doc, w).is_none_or(|k| matches!(k, FieldKind::Signature | FieldKind::Barcode)) || flags(doc, w) & PASSWORD != 0 && kind_of(doc, w) == Some(FieldKind::Text) {
                continue;
            }
            let name = full_name(doc, field_of(doc, w));
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Réglages du champ de rang `index` (None : bouton, ou champ que l'on ne sait pas régler).
pub fn props(plain: &[u8], page: i32, index: i32) -> Result<Option<FieldProps>> {
    let doc = Document::load_mem(plain).context("lecture du document")?;
    let pid = page_id(&doc, page)?;
    let Some(Object::Reference(w)) = usize::try_from(index).ok().and_then(|i| annots(&doc, pid).0.get(i).cloned()) else { return Ok(None) };
    Ok(props_of(&doc, w))
}

pub(crate) fn page_id(doc: &Document, page: i32) -> Result<ObjectId> {
    usize::try_from(page).ok().and_then(|p| doc.get_pages().into_values().nth(p)).context("bad_page")
}

/* ------------------------------------------------------------------ écriture */

/// Dictionnaire /AcroForm, sorti du catalogue au besoin, prêt à recevoir des champs : liste de
/// premier niveau, polices Helvetica et ZapfDingbats.
fn form(doc: &mut Document) -> Result<ObjectId> {
    let held = doc.catalog()?.get(b"AcroForm").ok().cloned();
    let id = match held {
        Some(Object::Reference(r)) if doc.get_dictionary(r).is_ok() => r,
        other => {
            let d = match other {
                Some(Object::Dictionary(d)) => d,
                _ => Dictionary::new(),
            };
            let id = doc.add_object(Object::Dictionary(d));
            doc.catalog_mut()?.set("AcroForm", Object::Reference(id));
            id
        }
    };
    let mut f = doc.get_dictionary(id)?.clone();
    // Formulaire XFA : les champs AcroForm n'en sont qu'un reflet, que le lecteur recrée.
    if f.has(b"XFA") {
        bail!("xfa");
    }
    let top = f.get(b"Fields").ok().and_then(|a| doc.dereference(a).ok()).and_then(|(_, a)| a.as_array().ok().cloned()).unwrap_or_default();
    f.set("Fields", Object::Array(top));
    let mut dr = dict_at(doc, f.get(b"DR").ok()).unwrap_or_default();
    let mut fonts = dict_at(doc, dr.get(b"Font").ok()).unwrap_or_default();
    if !fonts.has(b"Helv") {
        fonts.set("Helv", Object::Reference(doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" })));
    }
    if !fonts.has(b"ZaDb") {
        fonts.set("ZaDb", Object::Reference(doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "ZapfDingbats" })));
    }
    dr.set("Font", Object::Dictionary(fonts));
    f.set("DR", Object::Dictionary(dr));
    if !f.has(b"DA") {
        f.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
    }
    *doc.get_dictionary_mut(id)? = f;
    Ok(id)
}

pub(crate) fn rect_object(r: (f32, f32, f32, f32)) -> Object {
    Object::Array(vec![Object::Real(r.0), Object::Real(r.1), Object::Real(r.2), Object::Real(r.3)])
}

/// Rectangle affiché → contenu, ramené dans la page et à une taille utile.
pub(crate) fn place(frame: &Frame, r: [f32; 4]) -> Result<(f32, f32, f32, f32)> {
    if r.iter().any(|v| !v.is_finite()) {
        bail!("bad_rect");
    }
    let (pw, ph) = (frame.width(), frame.height());
    let (w, h) = (r[2].clamp(MIN, pw.max(MIN)), r[3].clamp(MIN, ph.max(MIN)));
    let (x, y) = (r[0].clamp(0.0, (pw - w).max(0.0)), r[1].clamp(0.0, (ph - h).max(0.0)));
    Ok(frame.rect_to_content(x, ph - (y + h), x + w, ph - y))
}

pub(crate) fn rect_of(doc: &Document, widget: ObjectId) -> Option<(f32, f32, f32, f32)> {
    let v: Vec<f32> = doc.get_dictionary(widget).ok()?.get(b"Rect").ok().and_then(|r| doc.dereference(r).ok())?.1.as_array().ok()?.iter().filter_map(number).collect();
    let [a, b, c, d] = v[..] else { return None };
    Some((a.min(c), b.min(d), a.max(c), b.max(d)))
}

/// Coché, vide, ou liste de choix à montrer.
enum Look<'a> {
    Empty,
    Mark { radio: bool },
    Lines { labels: &'a [String], size: f32 },
}

/// Texte d'une apparence, en WinAnsi (l'encodage de /Helv) ; un caractère absent devient « ? ».
pub(crate) fn win_ansi(s: &str) -> Vec<u8> {
    const HIGH: [char; 27] = ['€', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', 'Ž', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', 'ž', 'Ÿ'];
    const CODES: [u8; 27] = [0x80, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x8B, 0x8C, 0x8E, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0x9B, 0x9C, 0x9E, 0x9F];
    s.chars()
        .map(|c| match c as u32 {
            0x20..=0x7E | 0xA0..=0xFF => c as u8,
            _ => HIGH.iter().position(|h| *h == c).map_or(b'?', |i| CODES[i]),
        })
        .collect()
}

/// Apparence d'un widget, dessinée droite puis tournée comme lui (/MK /R).
fn look(doc: &mut Document, widget: ObjectId, helv: Option<ObjectId>, what: &Look) -> Result<ObjectId> {
    let (l, b, r, t) = rect_of(doc, widget).context("champ sans position")?;
    let mk = dict_at(doc, doc.get_dictionary(widget)?.get(b"MK").ok()).unwrap_or_default();
    let turn = mk.get(b"R").and_then(|r| r.as_i64()).unwrap_or(0).rem_euclid(360) / 90;
    let (cw, ch) = (r - l, t - b);
    let (w, h) = if turn % 2 == 1 { (ch, cw) } else { (cw, ch) };
    let back = mk.get(b"BG").ok().and_then(|c| c.as_array().ok()).and_then(|c| color(&c.iter().filter_map(number).collect::<Vec<_>>()));
    let border = border_of(doc, widget);
    let round = matches!(what, Look::Mark { radio: true }) || (kind_of(doc, widget) == Some(FieldKind::Radio));
    let mut s = Vec::new();
    let mut put = |x: String| s.extend_from_slice(x.as_bytes());
    // Contour : rectangle, ou cercle pour un bouton radio.
    let shape = |inset: f32| -> String {
        if !round {
            return format!("{inset:.2} {inset:.2} {:.2} {:.2} re ", w - 2.0 * inset, h - 2.0 * inset);
        }
        ellipse(w / 2.0, h / 2.0, (w.min(h) / 2.0 - inset).max(0.5))
    };
    if let Some([r, g, b]) = back {
        put(format!("q {r:.3} {g:.3} {b:.3} rg {}f Q ", shape(0.0)));
    }
    if let Some(([r, g, b], bw)) = border {
        put(format!("q {r:.3} {g:.3} {b:.3} RG {bw:.2} w {}S Q ", shape(bw / 2.0)));
    }
    let pad = border.map_or(1.0, |b| b.1 + 1.0);
    match what {
        Look::Empty => {}
        Look::Mark { radio: true } => put(format!("q 0 g {}f Q ", ellipse(w / 2.0, h / 2.0, w.min(h) / 4.0))),
        Look::Mark { radio: false } => {
            // Coche dessinée : la même partout, sans dépendre d'une police.
            let k = w.min(h);
            let (x, y) = ((w - k) / 2.0, (h - k) / 2.0);
            let p = |u: f32, v: f32| format!("{:.2} {:.2}", x + u * k, y + v * k);
            put(format!("q 0 G {:.2} w 1 J 1 j {} m {} l {} l S Q ", (k * 0.11).max(0.8), p(0.24, 0.5), p(0.43, 0.28), p(0.78, 0.74)));
        }
        Look::Lines { labels, size } => {
            let size = if *size > 0.0 { *size } else { 12.0 };
            put(format!("/Tx BMC q {pad:.2} {pad:.2} {:.2} {:.2} re W n BT /Helv {size:.2} Tf 0 g {:.2} TL {:.2} {:.2} Td ", w - 2.0 * pad, h - 2.0 * pad, size * 1.15, pad + 1.0, h - pad - size * 0.93));
            for label in labels.iter().take((h / size) as usize + 1) {
                let mut line = String::from("<");
                win_ansi(label).iter().for_each(|b| _ = write!(line, "{b:02X}"));
                put(line + "> Tj T* ");
            }
            put("ET Q EMC ".into());
        }
    }
    let mut res = Dictionary::new();
    if let Some(f) = helv {
        res.set("Font", dictionary! { "Helv" => f });
    }
    Ok(appearance(doc, (cw, ch), turn, res, s))
}

/// Apparence d'un cadre de `cw` × `ch` points, dont le contenu est dessiné droit puis tourné.
fn appearance(doc: &mut Document, (cw, ch): (f32, f32), turn: i64, resources: Dictionary, content: Vec<u8>) -> ObjectId {
    let (w, h) = if turn % 2 == 1 { (ch, cw) } else { (cw, ch) };
    let d = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "FormType" => 1,
        "BBox" => vec![Object::Integer(0), Object::Integer(0), Object::Real(w), Object::Real(h)],
        "Matrix" => barcode::turned(turn, cw, ch).iter().map(|v| Object::Real(*v)).collect::<Vec<_>>(),
        "Resources" => resources,
    };
    doc.add_object(Stream::new(d, content))
}

/// Dessine un code-barres dans l'apparence de son champ.
pub(crate) fn draw_code(doc: &mut Document, widget: ObjectId, style: &Style, value: &str) -> Result<Option<Problem>> {
    let (l, b, r, t) = rect_of(doc, widget).context("champ sans position")?;
    let (cw, ch) = (r - l, t - b);
    let (w, h) = if style.turn % 2 == 1 { (ch, cw) } else { (cw, ch) };
    let (content, problem) = style.draw(value, w, h);
    let n = appearance(doc, (cw, ch), style.turn, Dictionary::new(), content.into_bytes());
    doc.get_dictionary_mut(widget)?.set("AP", dictionary! { "N" => n });
    // Dimensions du code, en pouces, que la norme veut dans les réglages.
    for id in [widget, field_of(doc, widget)] {
        let Some(mut pmd) = doc.get_dictionary(id)?.get(b"PMD").ok().and_then(|o| dict_at(doc, Some(o))) else { continue };
        pmd.set("Width", w / 72.0);
        pmd.set("Height", h / 72.0);
        doc.get_dictionary_mut(id)?.set("PMD", pmd);
        break;
    }
    Ok(problem)
}

fn ellipse(cx: f32, cy: f32, r: f32) -> String {
    let k = r * 0.5523;
    format!(
        "{:.2} {cy:.2} m {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c ",
        cx + r, cx + r, cy + k, cx + k, cy + r, cy + r, cx - k, cy + r, cx - r, cy + k, cx - r, cx - r, cy - k, cx - k, cy - r, cy - r, cx + k, cy - r, cx + r, cy - k, cx + r
    )
}

/// Police /Helv du formulaire, si elle est rangée à part.
fn helv(doc: &Document) -> Option<ObjectId> {
    let f = dict_at(doc, doc.catalog().ok()?.get(b"AcroForm").ok())?;
    dict_at(doc, dict_at(doc, f.get(b"DR").ok())?.get(b"Font").ok())?.get(b"Helv").ok()?.as_reference().ok()
}

/// Valeur d'un champ à ressaisir pour que PDFium refasse son apparence ; None s'il est vide ou si sa
/// valeur ne peut pas être saisie telle quelle.
fn value_input(doc: &Document, widget: ObjectId) -> Option<FieldInput> {
    let v = inherited(doc, widget, b"V")?;
    let one = v.as_array().ok().and_then(|a| if a.len() == 1 { a.first().cloned() } else { None }).unwrap_or(v);
    let value = text(doc, &one);
    if value.is_empty() {
        return None;
    }
    match kind_of(doc, widget)? {
        FieldKind::Text => Some(FieldInput::Text { value }),
        kind @ (FieldKind::Combo | FieldKind::List) => {
            let at = options(doc, widget).iter().position(|(label, o)| *label == value || o.as_array().ok().and_then(|p| p.first()).is_some_and(|e| text(doc, e) == value));
            match at {
                Some(i) => Some(FieldInput::Choice { index: i as i32 }),
                None if kind == FieldKind::Combo && flags(doc, widget) & EDITABLE != 0 => Some(FieldInput::Text { value }),
                None => None,
            }
        }
        _ => None,
    }
}

/// Refait l'apparence d'un champ (tous ses widgets) après un changement de taille ou de réglage ;
/// renvoie la valeur à ressaisir.
fn redraw(doc: &mut Document, field: ObjectId) -> Result<Option<FieldInput>> {
    let widgets = widgets_of(doc, field);
    let Some(kind) = kind_of(doc, widgets[0]) else { return Ok(None) };
    let font = helv(doc);
    match kind {
        FieldKind::Checkbox | FieldKind::Radio => {
            for w in widgets {
                // Case d'un autre logiciel : son dessin est gardé, étiré à la nouvelle taille.
                let ours = doc.get_dictionary(w)?.get(b"NM").and_then(|n| n.as_str()).is_ok_and(|n| n.starts_with(OURS));
                if ours {
                    let on = on_state(doc, w).unwrap_or_else(|| b"Oui".to_vec());
                    draw_button(doc, w, kind, &on)?;
                }
            }
            Ok(None)
        }
        FieldKind::Signature => {
            for w in widgets {
                let n = look(doc, w, None, &Look::Empty)?;
                doc.get_dictionary_mut(w)?.set("AP", dictionary! { "N" => n });
            }
            Ok(None)
        }
        // Dessiné par `barcode::refresh`, une fois tous les champs à jour.
        FieldKind::Barcode => Ok(None),
        FieldKind::Text | FieldKind::Combo | FieldKind::List => {
            let refill = value_input(doc, widgets[0]);
            let held = inherited(doc, widgets[0], b"V").is_some_and(|v| !text(doc, &v).is_empty() || v.as_array().is_ok_and(|a| !a.is_empty()));
            if refill.is_none() && held {
                // Valeur impossible à ressaisir : mieux vaut son dessin étiré que rien.
                return Ok(None);
            }
            let labels: Vec<String> = if kind == FieldKind::List { options(doc, widgets[0]).into_iter().map(|o| o.0).collect() } else { Vec::new() };
            for w in &widgets {
                let what = if labels.is_empty() { Look::Empty } else { Look::Lines { labels: &labels, size: da_size(&da_of(doc, *w)) } };
                let n = look(doc, *w, font, &what)?;
                doc.get_dictionary_mut(*w)?.set("AP", dictionary! { "N" => n });
            }
            if refill.is_some() {
                // Sans valeur, la ressaisir est un vrai changement : PDFium redessine le champ.
                for id in widgets.iter().chain([&field]) {
                    let d = doc.get_dictionary_mut(*id)?;
                    d.remove(b"V");
                    d.remove(b"I");
                }
            }
            Ok(refill)
        }
    }
}

/// Apparences « coché » et « Off » d'une case ou d'un bouton radio.
fn draw_button(doc: &mut Document, widget: ObjectId, kind: FieldKind, on: &[u8]) -> Result<()> {
    let yes = look(doc, widget, None, &Look::Mark { radio: kind == FieldKind::Radio })?;
    let off = look(doc, widget, None, &Look::Empty)?;
    let mut n = Dictionary::new();
    n.set(on.to_vec(), Object::Reference(yes));
    n.set("Off", Object::Reference(off));
    let d = doc.get_dictionary_mut(widget)?;
    d.set("AP", dictionary! { "N" => n });
    if !d.has(b"AS") {
        d.set("AS", Object::Name(b"Off".to_vec()));
    }
    Ok(())
}

/// Premier nom libre : « base 1 », « base 2 »… (le point sépare les niveaux : interdit ici).
pub(crate) fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = base.replace('.', " ");
    let base = base.trim().trim_end_matches(|c: char| c.is_ascii_digit()).trim_end();
    let base = if base.is_empty() { "Champ" } else { base };
    (1..).map(|n| format!("{base} {n}")).find(|n| !taken(n)).unwrap_or_default()
}

fn new_id() -> Vec<u8> {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    [OURS, format!("{nonce:x}").as_bytes()].concat()
}

/// Widget neuf, sans apparence.
fn new_widget(page: ObjectId, rect: (f32, f32, f32, f32), quarter: i32) -> Dictionary {
    let mut mk = dictionary! { "BC" => BORDER.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>() };
    if quarter != 0 {
        mk.set("R", 90 * quarter as i64);
    }
    dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "F" => 4, "P" => page, "Rect" => rect_object(rect),
        "MK" => mk, "BS" => dictionary! { "W" => 1, "S" => "S" },
        "NM" => Object::String(new_id(), StringFormat::Literal),
    }
}

/// Exige un nom utilisable : non vide, un seul niveau, sans caractère de contrôle.
fn check_name(n: &str) -> Result<()> {
    if n.trim().is_empty() || n.contains('.') || n.chars().any(char::is_control) || n.chars().count() > 120 {
        bail!("bad_name");
    }
    Ok(())
}

/// Champ modifiable de rang `index` : son widget, rangé à part au besoin.
pub(crate) fn target(doc: &mut Document, list: &mut [Object], index: i32) -> Result<ObjectId> {
    let slot = usize::try_from(index).ok().and_then(|i| list.get_mut(i)).context("field_not_found")?;
    if let Object::Dictionary(d) = slot {
        *slot = Object::Reference(doc.add_object(Object::Dictionary(d.clone())));
    }
    let id = slot.as_reference().ok().filter(|id| doc.get_dictionary(*id).is_ok_and(is_widget)).context("field_not_found")?;
    // Champ déjà signé : le toucher casserait la signature.
    if kind_of(doc, id) == Some(FieldKind::Signature) && inherited(doc, id, b"V").is_some_and(|v| v.as_dict().is_ok()) {
        bail!("signed_field");
    }
    Ok(id)
}

/// Retire un widget de son champ, et le champ (puis ses parents) s'il ne reste rien.
fn detach(doc: &mut Document, form: ObjectId, widget: ObjectId) -> Result<()> {
    let mut gone = widget;
    for _ in 0..32 {
        let parent = doc.get_dictionary(gone)?.get(b"Parent").and_then(|p| p.as_reference()).ok();
        let Some(p) = parent.filter(|p| doc.get_dictionary(*p).is_ok()) else {
            let f = doc.get_dictionary_mut(form)?;
            if let Ok(a) = f.get_mut(b"Fields").and_then(|a| a.as_array_mut()) {
                a.retain(|o| o.as_reference().ok() != Some(gone));
            }
            break;
        };
        // Choix retiré : sa valeur part avec lui, et la liste /Opt suit les boutons.
        let on = on_state(doc, gone);
        let at = kids(doc, p).iter().position(|k| *k == gone);
        let left: Vec<Object> = kids(doc, p).into_iter().filter(|k| *k != gone).map(Object::Reference).collect();
        let empty = left.is_empty();
        let opt = doc.get_dictionary(p)?.get(b"Opt").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok().cloned());
        let is_button = inherited(doc, p, b"FT").is_some_and(|t| t.as_name().is_ok_and(|n| n == b"Btn"));
        let d = doc.get_dictionary_mut(p)?;
        d.set("Kids", Object::Array(left));
        if let (true, Some(mut o), Some(i)) = (is_button, opt, at)
            && i < o.len()
        {
            o.remove(i);
            d.set("Opt", Object::Array(o));
        }
        if on.is_some() && d.get(b"V").and_then(|v| v.as_name()).ok() == on.as_deref() {
            d.set("V", Object::Name(b"Off".to_vec()));
        }
        if !empty {
            break;
        }
        gone = p;
    }
    // Ordre de calcul : ne plus citer un champ disparu.
    let co = doc.get_dictionary(form)?.get(b"CO").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok().cloned());
    if let Some(mut co) = co {
        co.retain(|o| o.as_reference().ok().is_none_or(|r| r != gone && r != widget));
        doc.get_dictionary_mut(form)?.set("CO", Object::Array(co));
    }
    Ok(())
}

/// Règle un drapeau sur le champ (la valeur héritée est recopiée).
fn set_flags(doc: &mut Document, field: ObjectId, mask: i64, on: i64) -> Result<bool> {
    let old = flags(doc, field);
    let new = (old & !mask) | (on & mask);
    if new != old {
        doc.get_dictionary_mut(field)?.set("Ff", new);
    }
    Ok(new != old)
}

/// Change la valeur « coché » d'une case ou d'un bouton radio.
fn set_export(doc: &mut Document, field: ObjectId, widget: ObjectId, export: &str) -> Result<()> {
    let new = state_name(export)?;
    let export = export.trim();
    // Valeurs rangées dans /Opt (texte libre) : les noms d'états ne changent pas.
    if let Some(Object::Array(mut a)) = inherited(doc, widget, b"Opt") {
        let i = rank(doc, field, widget);
        if i < a.len() {
            a[i] = text_string(export);
            doc.get_dictionary_mut(field)?.set("Opt", Object::Array(a));
            return Ok(());
        }
    }
    let Some(old) = on_state(doc, widget) else { return Ok(()) };
    let same = |w: &ObjectId| *w != widget && on_state(doc, *w).is_some_and(|n| n == new);
    if kind_of(doc, widget) == Some(FieldKind::Radio) && widgets_of(doc, field).iter().any(same) {
        bail!("export_taken");
    }
    let mut ap = dict_at(doc, doc.get_dictionary(widget)?.get(b"AP").ok()).unwrap_or_default();
    for key in [&b"N"[..], b"D", b"R"] {
        if let Some(states) = dict_at(doc, ap.get(key).ok()).filter(|_| ap.get(key).is_ok_and(|o| doc.dereference(o).is_ok_and(|(_, o)| matches!(o, Object::Dictionary(_))))) {
            let renamed: Dictionary = states.iter().map(|(k, v)| (if *k == old { new.clone() } else { k.clone() }, v.clone())).collect();
            ap.set(key, Object::Dictionary(renamed));
        }
    }
    let shared = widgets_of(doc, field).iter().any(|w| *w != widget && on_state(doc, *w).as_deref() == Some(&old[..]));
    let d = doc.get_dictionary_mut(widget)?;
    d.set("AP", Object::Dictionary(ap));
    if d.get(b"AS").and_then(|s| s.as_name()).is_ok_and(|s| s == old) {
        d.set("AS", Object::Name(new.clone()));
    }
    let f = doc.get_dictionary_mut(field)?;
    if !shared && f.get(b"V").and_then(|v| v.as_name()).is_ok_and(|v| v == old) {
        f.set("V", Object::Name(new));
    }
    Ok(())
}

/// Remplace la taille dans une apparence par défaut, en gardant police et couleur.
fn with_size(da: &str, size: f32) -> String {
    let mut t: Vec<String> = da.split_whitespace().map(str::to_string).collect();
    match t.iter().position(|x| x == "Tf").filter(|i| *i >= 1) {
        Some(i) => t[i - 1] = format!("{size}"),
        None => t = vec!["/Helv".into(), format!("{size}"), "Tf".into(), "0".into(), "g".into()],
    }
    t.join(" ")
}

fn update(doc: &mut Document, widget: ObjectId, p: &FieldProps) -> Result<Option<FieldInput>> {
    let old = props_of(doc, widget).context("unsupported_field")?;
    let field = field_of(doc, widget);
    let widgets = widgets_of(doc, field);
    if p.name.trim() != old.name {
        // Seul le dernier niveau du nom change : les autres sont partagés avec d'autres champs.
        let own = doc.get_dictionary(field)?.get(b"T").map(|t| text(doc, t)).unwrap_or_default();
        let prefix = old.name.strip_suffix(&own).unwrap_or("");
        let name = p.name.trim();
        let last = name.strip_prefix(prefix).context("bad_name")?;
        check_name(last)?;
        if names(doc).contains_key(name) {
            bail!("name_taken");
        }
        doc.get_dictionary_mut(field)?.set("T", text_string(last));
        barcode::rename(doc, &old.name, name)?;
    }
    if p.label.trim() != old.label {
        let label = p.label.trim();
        for w in &widgets {
            if *w != field {
                doc.get_dictionary_mut(*w)?.remove(b"TU");
            }
        }
        let d = doc.get_dictionary_mut(field)?;
        // Vide mais présent : un nom hérité ne doit pas revenir.
        d.set("TU", text_string(label));
    }
    let bit = |on: bool, f: i64| if on { f } else { 0 };
    set_flags(doc, field, REQUIRED | READONLY, bit(p.required, REQUIRED) | bit(p.read_only, READONLY))?;
    let mut again = false;
    if old.field == FieldKind::Text {
        if p.comb && (p.max_len == 0 || p.multiline || p.password) {
            bail!("bad_comb");
        }
        if p.max_len != old.max_len {
            let d = doc.get_dictionary_mut(field)?;
            if p.max_len > 0 { d.set("MaxLen", p.max_len as i64) } else { _ = d.remove(b"MaxLen") }
            again = true;
        }
        again |= set_flags(doc, field, MULTILINE | PASSWORD | COMB, bit(p.multiline, MULTILINE) | bit(p.password, PASSWORD) | bit(p.comb, COMB))?;
    }
    if old.field == FieldKind::Combo {
        set_flags(doc, field, EDITABLE, bit(p.editable, EDITABLE))?;
    }
    if matches!(old.field, FieldKind::Combo | FieldKind::List) {
        let wanted: Vec<String> = p.options.iter().map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
        if wanted != old.options {
            // Un choix gardé garde aussi sa valeur d'export.
            let mut had = options(doc, widget);
            let list = wanted.iter().map(|label| had.iter().position(|o| o.0 == *label).map_or_else(|| text_string(label), |i| had.swap_remove(i).1)).collect();
            doc.get_dictionary_mut(field)?.set("Opt", Object::Array(list));
            for id in widgets.iter().chain([&field]) {
                doc.get_dictionary_mut(*id)?.remove(b"I");
            }
            // Valeur qui n'est plus proposée : effacée.
            if value_input(doc, widget).is_none() {
                doc.get_dictionary_mut(field)?.remove(b"V");
            }
            again = true;
        }
    }
    if matches!(old.field, FieldKind::Text | FieldKind::Combo | FieldKind::List) {
        if (p.font_size - old.font_size).abs() > 0.01 {
            let size = if p.font_size > 0.0 { p.font_size.clamp(2.0, 144.0) } else { 0.0 };
            for w in &widgets {
                let da = with_size(&da_of(doc, *w), size);
                doc.get_dictionary_mut(*w)?.set("DA", Object::string_literal(da));
            }
            again = true;
        }
        if p.align != old.align {
            for w in &widgets {
                doc.get_dictionary_mut(*w)?.set("Q", p.align.clamp(0, 2));
            }
            again = true;
        }
    }
    if matches!(old.field, FieldKind::Checkbox | FieldKind::Radio) && p.export.trim() != old.export {
        set_export(doc, field, widget, &p.export)?;
    }
    if let (FieldKind::Barcode, Some(b)) = (old.field, &p.barcode) {
        let same = old.barcode.as_ref().is_some_and(|o| o.foreign == b.foreign);
        barcode::set_settings(doc, field, b, same)?;
    }
    if p.border != old.border {
        for w in &widgets {
            let mut mk = dict_at(doc, doc.get_dictionary(*w)?.get(b"MK").ok()).unwrap_or_default();
            if p.border {
                mk.set("BC", BORDER.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>());
            } else {
                mk.remove(b"BC");
            }
            let d = doc.get_dictionary_mut(*w)?;
            d.set("MK", mk);
            if p.border {
                d.set("BS", dictionary! { "W" => 1, "S" => "S" });
            }
        }
        again = true;
    }
    if again { redraw(doc, field) } else { Ok(None) }
}

/// Copie un champ ; renvoie le nouveau widget (à placer dans /Annots).
fn duplicate(doc: &mut Document, form: ObjectId, frame: &Frame, page: ObjectId, widget: ObjectId) -> Result<ObjectId> {
    let p = props_of(doc, widget).context("unsupported_field")?;
    let field = field_of(doc, widget);
    let (l, b, r, t) = rect_of(doc, widget).context("champ sans position")?;
    let [x, y, w, h] = frame.rect_to_top(l, b, r, t);
    let below = y + h + 6.0;
    // En bas de page : à côté, plutôt que par-dessus.
    let at = if below + h <= frame.height() { [x, below, w, h] } else { [x + w + 6.0, y, w, h] };
    let mut d = doc.get_dictionary(widget)?.clone();
    for key in [&b"V"[..], b"DV", b"I", b"Kids", b"Parent", b"AA", b"A", b"StructParent", b"T", b"AS"] {
        d.remove(key);
    }
    d.set("P", Object::Reference(page));
    d.set("Rect", rect_object(place(frame, at)?));
    if p.field == FieldKind::Radio && field != widget {
        // Un choix de plus dans le groupe.
        let taken: Vec<String> = widgets_of(doc, field).iter().filter_map(|w| props_of(doc, *w)).map(|q| q.export).collect();
        let on = free_name(&p.export, |n| taken.iter().any(|t| t == n));
        d.set("Parent", Object::Reference(field));
        let ours = d.get(b"NM").and_then(|n| n.as_str()).is_ok_and(|n| n.starts_with(OURS));
        if ours {
            d.set("NM", Object::String(new_id(), StringFormat::Literal));
        } else {
            d.remove(b"NM");
        }
        let id = doc.add_object(Object::Dictionary(d));
        let mut all = doc.get_dictionary(field)?.get(b"Kids").ok().and_then(|k| doc.dereference(k).ok()).and_then(|(_, k)| k.as_array().ok().cloned()).unwrap_or_default();
        all.push(Object::Reference(id));
        let opt = inherited(doc, field, b"Opt").and_then(|o| o.as_array().ok().cloned());
        let node = doc.get_dictionary_mut(field)?;
        node.set("Kids", Object::Array(all));
        if let Some(mut o) = opt {
            // Valeurs rangées à part : l'état suit le rang du bouton.
            o.push(text_string(&on));
            let state = (o.len() - 1).to_string();
            node.set("Opt", Object::Array(o));
            draw_button(doc, id, FieldKind::Radio, state.as_bytes())?;
        } else {
            draw_button(doc, id, FieldKind::Radio, &state_name(&on)?)?;
        }
        return Ok(id);
    }
    // Réglages hérités recopiés : la copie est un champ de premier niveau, indépendant.
    for key in [&b"FT"[..], b"Ff", b"MaxLen", b"DA", b"Q", b"TU", b"Opt"] {
        if let Some(v) = inherited(doc, widget, key) {
            d.set(key, v);
        }
    }
    let taken = names(doc);
    let last = p.name.rsplit('.').next().unwrap_or_default();
    d.set("T", text_string(&free_name(last, |n| taken.contains_key(n))));
    d.set("NM", Object::String(new_id(), StringFormat::Literal));
    let on = on_state(doc, widget);
    let code = p.barcode.as_ref().filter(|b| !b.foreign);
    let script = inherited(doc, widget, b"AA").filter(|_| p.field == FieldKind::Barcode);
    let id = doc.add_object(Object::Dictionary(d));
    if let Some(b) = code {
        barcode::set_settings(doc, id, b, true)?;
    } else if let (Some(aa), Some(pmd)) = (script, inherited(doc, widget, b"PMD")) {
        let d = doc.get_dictionary_mut(id)?;
        d.set("AA", aa);
        d.set("PMD", pmd);
    }
    if p.field == FieldKind::Barcode {
        calculated(doc, form, id)?;
    }
    if matches!(p.field, FieldKind::Checkbox | FieldKind::Radio) {
        draw_button(doc, id, p.field, &on.unwrap_or_else(|| b"Oui".to_vec()))?;
    } else {
        redraw(doc, id)?;
    }
    doc.get_dictionary_mut(form)?.get_mut(b"Fields")?.as_array_mut()?.push(Object::Reference(id));
    Ok(id)
}

/// Ajoute un champ à l'ordre de calcul : les autres lecteurs n'exécutent que les scripts de cette liste.
fn calculated(doc: &mut Document, form: ObjectId, field: ObjectId) -> Result<()> {
    let mut co = doc.get_dictionary(form)?.get(b"CO").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok().cloned()).unwrap_or_default();
    co.push(Object::Reference(field));
    doc.get_dictionary_mut(form)?.set("CO", Object::Array(co));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add(doc: &mut Document, form: ObjectId, frame: &Frame, page: ObjectId, field: FieldKind, rect: [f32; 4], base: &str, choice: &str) -> Result<ObjectId> {
    let taken = names(doc);
    let name = text_string(&free_name(base, |n| taken.contains_key(n)));
    let mut w = new_widget(page, place(frame, rect)?, frame.rot);
    let ft = match field {
        FieldKind::Text | FieldKind::Barcode => "Tx",
        FieldKind::Checkbox | FieldKind::Radio => "Btn",
        FieldKind::Combo | FieldKind::List => "Ch",
        FieldKind::Signature => "Sig",
    };
    let on = free_name(choice, |_| false);
    let (id, top) = if field == FieldKind::Radio {
        let group = doc.add_object(dictionary! { "FT" => ft, "Ff" => RADIO | NO_TOGGLE_OFF, "T" => name, "V" => "Off" });
        w.set("Parent", Object::Reference(group));
        let id = doc.add_object(w);
        doc.get_dictionary_mut(group)?.set("Kids", vec![Object::Reference(id)]);
        (id, group)
    } else {
        w.set("FT", ft);
        w.set("T", name);
        if matches!(field, FieldKind::Text | FieldKind::Combo | FieldKind::List | FieldKind::Barcode) {
            w.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
        }
        if matches!(field, FieldKind::Combo | FieldKind::List) {
            w.set("Ff", if field == FieldKind::Combo { COMBO } else { 0 });
            w.set("Opt", (1..=3).map(|n| text_string(&format!("{} {n}", choice.trim()))).collect::<Vec<_>>());
        }
        if field == FieldKind::Barcode {
            // Fond blanc : lisible même posé sur une couleur.
            w.set("Ff", READONLY | MULTILINE);
            let mut mk = dict_at(doc, w.get(b"MK").ok()).unwrap_or_default();
            mk.remove(b"BC");
            mk.set("BG", vec![Object::Integer(1)]);
            w.set("MK", mk);
            w.remove(b"BS");
        }
        let id = doc.add_object(w);
        (id, id)
    };
    if field == FieldKind::Barcode {
        // Tous les champs déjà là, à ajuster dans les réglages.
        let b = Barcode { fields: codable(doc), names: true, ..Default::default() };
        barcode::set_settings(doc, id, &b, true)?;
        calculated(doc, form, id)?;
    }
    if matches!(field, FieldKind::Checkbox | FieldKind::Radio) {
        let on = if field == FieldKind::Radio { on } else { "Oui".into() };
        // Signe utilisé par les autres logiciels s'ils redessinent le bouton.
        let mut mk = dict_at(doc, doc.get_dictionary(id)?.get(b"MK").ok()).unwrap_or_default();
        mk.set("CA", Object::string_literal(if field == FieldKind::Radio { "l" } else { "4" }));
        let d = doc.get_dictionary_mut(id)?;
        d.set("MK", mk);
        d.set("DA", Object::string_literal("/ZaDb 0 Tf 0 g"));
        draw_button(doc, id, field, &state_name(&on)?)?;
    } else {
        redraw(doc, id)?;
    }
    doc.get_dictionary_mut(form)?.get_mut(b"Fields")?.as_array_mut()?.push(Object::Reference(top));
    Ok(id)
}

/// Premier nom libre pour un champ repéré : son libellé, puis « libellé 2 », « libellé 3 »…
fn label_name(label: &str, taken: &HashSet<String>) -> String {
    let clean: String = label.chars().map(|c| if c == '.' || c.is_control() { ' ' } else { c }).collect();
    let base: String = clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    let base = base.trim_end();
    if base.is_empty() {
        return free_name("", |n| taken.contains(n));
    }
    std::iter::once(base.to_string()).chain((2..).map(|n| format!("{base} {n}"))).find(|n| !taken.contains(n)).unwrap_or_default()
}

/// Rangs des champs ajoutés, page par page.
pub type AddedFields = Vec<(i32, Vec<i32>)>;

/// Ajoute des champs repérés ([`crate::detect`]) sur plusieurs pages à la fois : sans contour, le
/// dessin de la page en a déjà un. `bases` : nom des champs sans libellé, par type ; `choice` : valeur
/// d'un bouton radio sans texte. Renvoie les rangs des champs ajoutés, page par page.
pub fn add_found(plain: &[u8], pages: &[(i32, Frame, Vec<Found>)], bases: &HashMap<FieldKind, String>, choice: &str) -> Result<(Vec<u8>, AddedFields)> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let form = form(&mut doc)?;
    let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut taken: HashSet<String> = names(&doc).into_keys().collect();
    let mut top: Vec<Object> = Vec::new();
    let mut out = Vec::new();
    for (page, frame, found) in pages {
        let pid = *usize::try_from(*page).ok().and_then(|p| ids.get(p)).context("bad_page")?;
        let (mut list, holder) = annots(&doc, pid);
        let mut groups: HashMap<usize, (ObjectId, HashSet<String>)> = HashMap::new();
        let mut added = Vec::new();
        for f in found {
            let base = bases.get(&f.field).map_or("Champ", String::as_str);
            let title = if f.field == FieldKind::Radio { &f.question } else { &f.label };
            let mut fresh = || {
                let name = if title.trim().is_empty() { free_name(base, |n| taken.contains(n)) } else { label_name(title, &taken) };
                taken.insert(name.clone());
                text_string(&name)
            };
            let mut w = new_widget(pid, place(frame, f.rect)?, frame.rot);
            let mut mk = dict_at(&doc, w.get(b"MK").ok()).unwrap_or_default();
            mk.remove(b"BC");
            w.remove(b"BS");
            if !f.label.is_empty() {
                w.set("TU", text_string(&f.label));
            }
            match f.field {
                FieldKind::Checkbox | FieldKind::Radio => {
                    let radio = f.field == FieldKind::Radio;
                    mk.set("CA", Object::string_literal(if radio { "l" } else { "4" }));
                    w.set("DA", Object::string_literal("/ZaDb 0 Tf 0 g"));
                    let mut on = b"Oui".to_vec();
                    if radio {
                        let key = f.group.unwrap_or(usize::MAX);
                        let (group, used) = match groups.entry(key) {
                            Entry::Occupied(e) => e.into_mut(),
                            Entry::Vacant(e) => {
                                let id = doc.add_object(dictionary! { "FT" => "Btn", "Ff" => RADIO | NO_TOGGLE_OFF, "T" => fresh(), "V" => "Off", "Kids" => Vec::<Object>::new() });
                                top.push(Object::Reference(id));
                                e.insert((id, HashSet::new()))
                            }
                        };
                        // Valeur : le texte du bouton s'il peut s'écrire comme un nom d'état.
                        let text = if state_name(&f.label).is_ok() { label_name(&f.label, used) } else { free_name(choice, |n| used.contains(n)) };
                        on = state_name(&text)?;
                        used.insert(text);
                        w.set("Parent", Object::Reference(*group));
                    } else {
                        w.set("FT", "Btn");
                        w.set("T", fresh());
                    }
                    w.set("MK", mk);
                    let parent = w.get(b"Parent").and_then(|p| p.as_reference()).ok();
                    let id = doc.add_object(w);
                    match parent {
                        Some(p) => doc.get_dictionary_mut(p)?.get_mut(b"Kids")?.as_array_mut()?.push(Object::Reference(id)),
                        None => top.push(Object::Reference(id)),
                    }
                    draw_button(&mut doc, id, f.field, &on)?;
                    added.push(id);
                }
                _ => {
                    let signature = f.field == FieldKind::Signature;
                    w.set("FT", if signature { "Sig" } else { "Tx" });
                    w.set("T", fresh());
                    w.set("MK", mk);
                    if !signature {
                        w.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
                        if f.comb > 0 {
                            w.set("MaxLen", f.comb as i64);
                        }
                        w.set("Ff", if f.comb > 0 { COMB } else if f.multiline { MULTILINE } else { 0 });
                    }
                    let id = doc.add_object(w);
                    redraw(&mut doc, id)?;
                    top.push(Object::Reference(id));
                    added.push(id);
                }
            }
        }
        let start = list.len() as i32;
        out.push((*page, (start..start + added.len() as i32).collect()));
        list.extend(added.into_iter().map(Object::Reference));
        set_annots(&mut doc, pid, list, holder)?;
    }
    doc.get_dictionary_mut(form)?.get_mut(b"Fields")?.as_array_mut()?.extend(top);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).context("écriture du document")?;
    Ok((bytes, out))
}

/// Applique `op` à la page `page` d'un PDF en clair.
pub fn apply(plain: &[u8], page: i32, frame: &Frame, op: &FormOp) -> Result<Edited> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let pid = page_id(&doc, page)?;
    let form = form(&mut doc)?;
    let (mut list, holder) = annots(&doc, pid);
    // Champs touchés, désignés par leur objet : leur rang peut changer.
    let mut touched: Vec<ObjectId> = Vec::new();
    let mut refill: Vec<(ObjectId, FieldInput)> = Vec::new();
    match op {
        FormOp::Add { field, rect, base, choice } => {
            let id = add(&mut doc, form, frame, pid, *field, *rect, base, choice)?;
            list.push(Object::Reference(id));
            touched.push(id);
        }
        FormOp::Place { items } => {
            for (index, rect) in items {
                let id = target(&mut doc, &mut list, *index)?;
                let old = rect_of(&doc, id).context("champ sans position")?;
                let new = place(frame, *rect)?;
                doc.get_dictionary_mut(id)?.set("Rect", rect_object(new));
                touched.push(id);
                if ((new.2 - new.0) - (old.2 - old.0)).abs() > 0.05 || ((new.3 - new.1) - (old.3 - old.1)).abs() > 0.05 {
                    let field = field_of(&doc, id);
                    if let Some(v) = redraw(&mut doc, field)? {
                        refill.push((id, v));
                    }
                }
            }
        }
        FormOp::Update { index, props } => {
            let id = target(&mut doc, &mut list, *index)?;
            if let Some(v) = update(&mut doc, id, props)? {
                refill.push((id, v));
            }
            touched.push(id);
        }
        FormOp::Duplicate { index } => {
            let id = target(&mut doc, &mut list, *index)?;
            let copy = duplicate(&mut doc, form, frame, pid, id)?;
            // Juste après l'original dans l'ordre de tabulation.
            list.insert(*index as usize + 1, Object::Reference(copy));
            touched.push(copy);
        }
        FormOp::Delete { indexes } => {
            let mut gone = HashSet::new();
            for i in indexes {
                let id = target(&mut doc, &mut list, *i)?;
                if gone.insert(id) {
                    detach(&mut doc, form, id)?;
                }
            }
            list.retain(|o| o.as_reference().ok().is_none_or(|r| !gone.contains(&r)));
        }
        FormOp::Order { indexes } => {
            let widget = |o: &Object| doc.dereference(o).ok().and_then(|(_, o)| o.as_dict().ok()).is_some_and(is_widget);
            let slots: Vec<usize> = (0..list.len()).filter(|i| widget(&list[*i])).collect();
            let wanted: Vec<usize> = indexes.iter().filter_map(|i| usize::try_from(*i).ok()).collect();
            let mut sorted = wanted.clone();
            sorted.sort_unstable();
            if sorted != slots {
                bail!("field_not_found");
            }
            // Les champs échangent leurs places ; les commentaires gardent les leurs.
            let moved: Vec<Object> = wanted.iter().map(|i| list[*i].clone()).collect();
            for (slot, o) in slots.into_iter().zip(moved) {
                list[slot] = o;
            }
            // Ordre des widgets, et non un tri automatique par lignes ou colonnes.
            doc.get_dictionary_mut(pid)?.set("Tabs", "W");
        }
    }
    set_annots(&mut doc, pid, list.clone(), holder)?;
    // Codes-barres : valeurs en cours de réécriture comprises.
    let mut typed: HashMap<ObjectId, String> = HashMap::new();
    for (id, v) in &refill {
        let value = match v {
            FieldInput::Text { value } => value.clone(),
            FieldInput::Choice { index } => {
                let all = options(&doc, *id);
                let Some((label, o)) = all.get(*index as usize) else { continue };
                o.as_array().ok().and_then(|p| p.first()).map_or_else(|| label.clone(), |e| text(&doc, e))
            }
            FieldInput::Checked { .. } => continue,
        };
        typed.insert(field_of(&doc, *id), value);
    }
    let moved: HashSet<ObjectId> = touched.iter().filter(|id| doc.objects.contains_key(id)).map(|id| field_of(&doc, *id)).collect();
    let unread = barcode::refresh(&mut doc, &typed, &moved)?;
    let at = |id: ObjectId| list.iter().position(|o| o.as_reference().ok() == Some(id)).map(|i| i as i32);
    let selected = touched.iter().filter_map(|id| at(*id)).collect();
    let refill = refill.into_iter().filter_map(|(id, v)| Some((at(id)?, v))).collect();
    doc.prune_objects();
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).context("écriture du document")?;
    Ok(Edited { bytes, selected, refill, unread })
}

/// Applique `op`, relit le document et refait l'apparence des champs remplis ; renvoie aussi les
/// rangs des champs touchés et les codes-barres qui ne se liront pas.
pub fn edit<'a>(pdfium: &'a pdfium_render::prelude::Pdfium, plain: &[u8], page: i32, frame: &Frame, op: &FormOp) -> Result<(pdfium_render::prelude::PdfDocument<'a>, Vec<i32>, Vec<Unread>)> {
    let e = apply(plain, page, frame, op)?;
    let doc = pdfium.load_pdf_from_byte_vec(e.bytes, None).map_err(|err| anyhow::anyhow!("{err:?}"))?;
    if !e.refill.is_empty() {
        let p = doc.pages().get(page).map_err(|err| anyhow::anyhow!("{err:?}"))?;
        for (index, value) in &e.refill {
            crate::fill::set_field_opts(&doc, &p, *index, value, true)?;
        }
    }
    Ok((doc, e.selected, e.unread))
}
