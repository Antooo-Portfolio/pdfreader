//! Phase 2, « Champs code-barres » : un champ dont la valeur se lit avec un téléphone ou un lecteur.
//!
//! Dans un PDF, c'est un champ de texte qui porte un dictionnaire /PMD (sorte de code, taille des
//! modules). Sa valeur est calculée à partir des autres champs, par un script que tout lecteur sait
//! exécuter ; celui écrit ici est reconnu et calculé sans l'exécuter. PDFium ne sait pas dessiner le
//! code : son apparence est refaite ici à chaque changement de valeur.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use anyhow::{Context, Result};
use lopdf::{Dictionary, Document, Object, ObjectId, dictionary, text_string};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::formedit::{border_of, color, field_of, inherited, names, number, text};
use crate::surgery::dict_at;

/* ------------------------------------------------------------------ symboles */

/// Sorte de code-barres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Symbology {
    #[default]
    Qr,
    Pdf417,
    DataMatrix,
}

/// Dessin d'un code : `w` × `h` modules, chacun `tall` fois plus haut que large.
struct Symbol {
    w: usize,
    h: usize,
    tall: f32,
    /// Marge claire obligatoire autour, en largeurs de module.
    quiet: f32,
    dark: Vec<bool>,
}

impl Symbol {
    /// Largeur d'un module quand le code remplit au mieux `width` × `height`.
    fn module(&self, width: f32, height: f32) -> f32 {
        (width / (self.w as f32 + 2.0 * self.quiet)).min(height / (self.h as f32 * self.tall + 2.0 * self.quiet))
    }
}

/// Texte codé, dans la forme qui donne les plus gros modules pour ce cadre. None : trop long.
fn encode(kind: Symbology, text: &str, width: f32, height: f32) -> Option<Symbol> {
    match kind {
        Symbology::Qr => {
            use qrcodegen::{QrCode, QrCodeEcc};
            let qr = [QrCodeEcc::Medium, QrCodeEcc::Low].into_iter().find_map(|ecc| QrCode::encode_text(text, ecc).ok())?;
            let n = qr.size();
            Some(Symbol { w: n as usize, h: n as usize, tall: 1.0, quiet: 4.0, dark: (0..n * n).map(|i| qr.get_module(i % n, i / n)).collect() })
        }
        Symbology::DataMatrix => {
            use datamatrix::{DataMatrix, SymbolList};
            let shapes = [SymbolList::default().enforce_square(), SymbolList::default().enforce_rectangular()];
            let all = shapes.into_iter().filter_map(|s| DataMatrix::encode_str(text, s).ok()).map(|code| {
                let map = code.bitmap();
                let (w, h) = (map.width(), map.height());
                let mut dark = vec![false; w * h];
                map.pixels().for_each(|(x, y)| dark[y * w + x] = true);
                Symbol { w, h, tall: 1.0, quiet: 2.0, dark }
            });
            all.max_by(|a, b| a.module(width, height).total_cmp(&b.module(width, height)))
        }
        Symbology::Pdf417 => pdf417(text, width, height),
    }
}

/// Traits des mots de code PDF417 (norme ISO/IEC 15438) : trois séries de 929, 16 derniers modules de
/// chacun (le premier est toujours noir), octet fort en tête.
static BARS: &[u8; 2 * 3 * 929] = include_bytes!("pdf417.bin");

fn pdf417(text: &str, width: f32, height: f32) -> Option<Symbol> {
    /// Mots de code au plus dans un symbole.
    const WORDS: usize = 928;
    if text.len() > 2 * WORDS {
        return None;
    }
    let mut words = vec![0];
    if text.is_ascii() && !text.bytes().any(|b| b < b' ' && !matches!(b, b'\t' | b'\n' | b'\r')) {
        compact_text(text, &mut words);
    } else {
        // Page de codes UTF-8, puis octets.
        words.extend([927, 26]);
        compact_bytes(text.as_bytes(), &mut words);
    }
    let used = words.len();
    // Correction d'erreurs conseillée par la norme pour cette longueur, moins si la place manque.
    let wanted = match used {
        ..=40 => 2,
        41..=160 => 3,
        161..=320 => 4,
        _ => 5,
    };
    let level = (0..=wanted).rev().find(|l| used + (2 << l) <= WORDS)?;
    let check = 2usize << level;
    let shape = |cols: usize| {
        let rows = (used + check).div_ceil(cols).max(3);
        (rows <= 90 && rows * cols <= WORDS).then(|| Symbol { w: 17 * (cols + 4) + 1, h: rows, tall: 3.0, quiet: 2.0, dark: Vec::new() })
    };
    let (cols, mut s) = (1..=30).filter_map(|c| Some((c, shape(c)?))).max_by(|a, b| a.1.module(width, height).total_cmp(&b.1.module(width, height)))?;
    let rows = s.h;
    words.resize(rows * cols - check, 900);
    words[0] = words.len() as u32;
    correct(&mut words, check);
    let mut put = |bits: u32, n: u32| s.dark.extend((0..n).rev().map(|i| bits >> i & 1 == 1));
    for row in 0..rows {
        let set = row % 3;
        let bars = |word: usize| 0x10000 | u32::from(BARS[2 * (set * 929 + word)]) << 8 | u32::from(BARS[2 * (set * 929 + word) + 1]);
        // De chaque côté : numéro de la ligne, nombre de lignes, de colonnes, et correction.
        let side = [(rows - 1) / 3, level * 3 + (rows - 1) % 3, cols - 1];
        put(0b1_1111_1110_1010_1000, 17);
        put(bars(row / 3 * 30 + side[set]), 17);
        (0..cols).for_each(|c| put(bars(words[row * cols + c] as usize), 17));
        put(bars(row / 3 * 30 + side[(set + 2) % 3]), 17);
        put(0b11_1111_1010_0010_1001, 18);
    }
    Some(s)
}

/// Compaction « texte » : deux signes par mot, quatre alphabets et des codes pour passer de l'un à l'autre.
fn compact_text(text: &str, out: &mut Vec<u32>) {
    const MIXED: &[u8] = b"0123456789&\r\t,:#-.$/+%*=^";
    const PUNCT: &[u8] = b";<>@[\\]_`~!\r\t,:\n-.$/\"|*()?{}'";
    #[derive(Clone, Copy, PartialEq)]
    enum Set {
        Upper,
        Lower,
        Mixed,
        Punct,
    }
    let at = |list: &[u8], c: u8| list.iter().position(|x| *x == c).map(|i| i as u32);
    let code = |set: Set, c: u8| match set {
        Set::Upper if c == b' ' || c.is_ascii_uppercase() => Some(if c == b' ' { 26 } else { u32::from(c - b'A') }),
        Set::Lower if c == b' ' || c.is_ascii_lowercase() => Some(if c == b' ' { 26 } else { u32::from(c - b'a') }),
        Set::Mixed => if c == b' ' { Some(26) } else { at(MIXED, c) },
        Set::Punct => at(PUNCT, c),
        _ => None,
    };
    let text = text.as_bytes();
    let mut codes: Vec<u32> = Vec::new();
    let mut set = Set::Upper;
    let mut i = 0;
    while let Some(&c) = text.get(i) {
        if let Some(k) = code(set, c) {
            codes.push(k);
            i += 1;
            continue;
        }
        if set == Set::Punct {
            codes.push(29);
            set = Set::Upper;
            continue;
        }
        let to = [Set::Upper, Set::Lower, Set::Mixed].into_iter().find(|s| *s != set && code(*s, c).is_some()).unwrap_or(Set::Punct);
        // Un seul signe : passage pour lui seul.
        let once = |k: u32| [29, k];
        match (set, to) {
            (Set::Mixed, Set::Punct) if text.get(i + 1).is_some_and(|n| code(Set::Punct, *n).is_some()) => codes.push(25),
            (_, Set::Punct) => {
                codes.extend(once(code(Set::Punct, c).unwrap_or(0)));
                i += 1;
                continue;
            }
            (Set::Lower, Set::Upper) => {
                if text.get(i + 1).is_some_and(u8::is_ascii_uppercase) {
                    codes.extend([28, 28]);
                } else {
                    codes.extend([27, u32::from(c - b'A')]);
                    i += 1;
                    continue;
                }
            }
            (_, Set::Lower) => codes.push(27),
            (_, _) => codes.push(28),
        }
        set = to;
    }
    if codes.len() % 2 == 1 {
        codes.push(29);
    }
    out.extend(codes.as_chunks::<2>().0.iter().map(|[a, b]| 30 * a + b));
}

/// Compaction « octets » : six octets en cinq mots, le reste tel quel.
fn compact_bytes(bytes: &[u8], out: &mut Vec<u32>) {
    let (six, rest) = bytes.as_chunks::<6>();
    out.push(if rest.is_empty() { 924 } else { 901 });
    for b in six {
        let mut n = b.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
        let mut five = [0; 5];
        for w in five.iter_mut().rev() {
            *w = (n % 900) as u32;
            n /= 900;
        }
        out.extend(five);
    }
    out.extend(rest.iter().map(|b| u32::from(*b)));
}

/// Ajoute `n` mots de correction (Reed-Solomon modulo 929, racines 3, 3², 3³…).
fn correct(words: &mut Vec<u32>, n: usize) {
    const P: u32 = 929;
    // Polynôme générateur, terme de plus haut degré (1) sous-entendu.
    let mut poly = vec![0u32; n];
    let mut root = 1;
    for k in 0..n {
        root = root * 3 % P;
        // poly × (x − root), en partant du degré k.
        for i in (0..=k).rev() {
            let high = if i == k { 1 } else { poly[i] };
            let low = if i == 0 { 0 } else { poly[i - 1] };
            if i == k && k + 1 < n {
                poly[k + 1] = 0;
            }
            poly[i] = (low + (P - root) * high) % P;
        }
    }
    let mut left = vec![0u32; n];
    for w in words.iter() {
        let t = (w + left[n - 1]) % P;
        for i in (0..n).rev() {
            let low = if i == 0 { 0 } else { left[i - 1] };
            left[i] = (low + (P - t) * poly[i]) % P;
        }
    }
    words.extend(left.iter().rev().map(|v| (P - v) % P));
}

/// Rectangles noirs du code (gauche, haut, largeur, hauteur en modules) : chaque suite de modules d'une
/// ligne, prolongée vers le bas tant qu'elle se répète.
fn bars(s: &Symbol) -> Vec<[usize; 4]> {
    let mut open: Vec<[usize; 4]> = Vec::new();
    let mut out = Vec::new();
    for y in 0..s.h {
        let mut now = Vec::new();
        let mut x = 0;
        while x < s.w {
            if !s.dark[y * s.w + x] {
                x += 1;
                continue;
            }
            let from = x;
            while x < s.w && s.dark[y * s.w + x] {
                x += 1;
            }
            match open.iter().position(|r| r[0] == from && r[2] == x - from) {
                Some(i) => {
                    let mut r = open.swap_remove(i);
                    r[3] += 1;
                    now.push(r);
                }
                None => now.push([from, y, x - from, 1]),
            }
        }
        out.append(&mut open);
        open = now;
    }
    out.append(&mut open);
    out
}

/* ------------------------------------------------------------------ contenu */

/// Réglages d'un code-barres.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Barcode {
    pub symbology: Symbology,
    /// Texte toujours le même (une adresse web, par exemple) ; None : valeurs des champs cités.
    pub fixed: Option<String>,
    /// Champs dont les valeurs sont codées, dans l'ordre, séparées par des tabulations.
    pub fields: Vec<String>,
    /// Première ligne : noms des champs.
    pub names: bool,
    /// Contenu réglé par un autre logiciel : seule la sorte de code peut changer.
    pub foreign: bool,
    /// Champs du document qui peuvent être codés (lecture seulement).
    pub available: Vec<String>,
}

pub(crate) const MARK: &str = "/*PDFReader-barcode*/";

impl Barcode {
    /// Script de calcul, compris par les autres lecteurs.
    fn script(&self) -> String {
        let list = serde_json::to_string(&self.fields).unwrap_or_else(|_| "[]".into());
        format!(
            "{MARK} var F={list}, N={};\nvar c=function(v){{return String(v).replace(/[\\t\\r\\n]+/g,\" \");}}, h=[], d=[];\nfor(var i=0;i<F.length;i++){{var f=getField(F[i]);if(f){{h.push(c(F[i]));d.push(c(f.valueAsString));}}}}\nevent.value=(N?h.join(\"\\t\")+\"\\n\":\"\")+d.join(\"\\t\");",
            self.names
        )
    }

    /// Champs et noms relus d'un script écrit par [`Barcode::script`].
    fn parse(script: &str) -> Option<(Vec<String>, bool)> {
        let list = script.trim_start().strip_prefix(MARK)?.trim_start().strip_prefix("var F=")?;
        let mut read = serde_json::Deserializer::from_str(list).into_iter::<Vec<String>>();
        let fields = read.next()?.ok()?;
        Some((fields, list[read.byte_offset()..].starts_with(", N=true")))
    }
}

/// Texte à coder : une ligne de noms si demandée, puis une ligne de valeurs. Un champ disparu est omis.
fn content(fields: &[String], names: bool, value: impl Fn(&str) -> Option<String>) -> String {
    let clean = |s: &str| {
        let mut out = String::new();
        for c in s.chars() {
            match c {
                '\t' | '\r' | '\n' if out.ends_with('\u{0}') => {}
                '\t' | '\r' | '\n' => out.push('\u{0}'),
                c => out.push(c),
            }
        }
        out.replace('\u{0}', " ")
    };
    let found: Vec<(String, String)> = fields.iter().filter_map(|f| Some((clean(f), clean(&value(f)?)))).collect();
    let line = |pick: fn(&(String, String)) -> &str| found.iter().map(pick).collect::<Vec<_>>().join("\t");
    let values = line(|f| &f.1);
    if names { format!("{}\n{values}", line(|f| &f.0)) } else { values }
}

/// Valeur d'un code-barres écrit ici, calculée sans exécuter son script. None : autre script.
pub(crate) fn computed(script: &str, values: &HashMap<String, String>) -> Option<String> {
    let (fields, names) = Barcode::parse(script)?;
    Some(content(&fields, names, |f| values.get(f).cloned()))
}

/* ------------------------------------------------------------------ dessin */

/// Ce qui empêche le code d'être lu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    /// Modules trop fins pour une impression courante : le champ est à agrandir.
    Small,
    /// Plus de texte que cette sorte de code n'en contient.
    TooLong,
}

/// Côté minimal d'un module : trois points d'une imprimante à 300 points par pouce.
const MIN_MODULE: f32 = 0.72;

/// Aspect d'un champ code-barres, lu une fois dans le document.
#[derive(Debug, Clone)]
pub struct Style {
    symbology: Symbology,
    back: Option<[f32; 3]>,
    border: Option<([f32; 3], f32)>,
    /// Quarts de tour (/MK /R).
    pub(crate) turn: i64,
}

impl Style {
    fn of(doc: &Document, widget: ObjectId) -> Option<Style> {
        let pmd = dict_at(doc, Some(&inherited(doc, widget, b"PMD")?))?;
        let symbology = match pmd.get(b"Symbology").and_then(|s| s.as_name()).unwrap_or_default() {
            b"PDF417" => Symbology::Pdf417,
            b"DataMatrix" => Symbology::DataMatrix,
            _ => Symbology::Qr,
        };
        let mk = dict_at(doc, doc.get_dictionary(widget).ok()?.get(b"MK").ok()).unwrap_or_default();
        let back = mk.get(b"BG").ok().and_then(|c| c.as_array().ok()).and_then(|c| color(&c.iter().filter_map(number).collect::<Vec<_>>()));
        Some(Style { symbology, back, border: border_of(doc, widget), turn: mk.get(b"R").and_then(|r| r.as_i64()).unwrap_or(0).rem_euclid(360) / 90 })
    }

    /// Contenu de l'apparence d'un champ de `w` × `h` points, droit, depuis son coin bas gauche.
    pub(crate) fn draw(&self, text: &str, w: f32, h: f32) -> (String, Option<Problem>) {
        let mut s = String::new();
        if let Some([r, g, b]) = self.back {
            _ = write!(s, "q {r:.3} {g:.3} {b:.3} rg 0 0 {w:.2} {h:.2} re f Q ");
        }
        let mut pad = 0.0;
        if let Some(([r, g, b], bw)) = self.border {
            _ = write!(s, "q {r:.3} {g:.3} {b:.3} RG {bw:.2} w {:.2} {:.2} {:.2} {:.2} re S Q ", bw / 2.0, bw / 2.0, w - bw, h - bw);
            pad = bw;
        }
        if text.is_empty() {
            return (s, None);
        }
        let (iw, ih) = ((w - 2.0 * pad).max(1.0), (h - 2.0 * pad).max(1.0));
        let Some(code) = encode(self.symbology, text, iw, ih) else {
            // Barré : mieux vaut un code visiblement absent qu'un cadre vide.
            _ = write!(s, "q 0.6 G 1 w {pad:.2} {pad:.2} m {:.2} {:.2} l {pad:.2} {:.2} m {:.2} {pad:.2} l S Q ", w - pad, h - pad, h - pad, w - pad);
            return (s, Some(Problem::TooLong));
        };
        let m = code.module(iw, ih);
        let (x, y) = ((w - code.w as f32 * m) / 2.0, (h + code.h as f32 * code.tall * m) / 2.0);
        // Un seul tracé : aucun filet clair entre deux modules voisins.
        _ = write!(s, "q 0 g {m:.4} 0 0 {:.4} {x:.3} {y:.3} cm ", -m * code.tall);
        for [x, y, w, h] in bars(&code) {
            _ = write!(s, "{x} {y} {w} {h} re ");
        }
        s.push_str("f Q");
        (s, (m < MIN_MODULE).then_some(Problem::Small))
    }
}

/// Matrice d'un champ tourné (/MK /R), pour un cadre de `cw` × `ch` points.
pub(crate) fn turned(turn: i64, cw: f32, ch: f32) -> [f32; 6] {
    match turn {
        1 => [0.0, 1.0, -1.0, 0.0, cw, 0.0],
        2 => [-1.0, 0.0, 0.0, -1.0, cw, ch],
        3 => [0.0, -1.0, 1.0, 0.0, 0.0, ch],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    }
}

/// Aspect des champs code-barres du document en clair, par nom.
pub fn styles(plain: &[u8]) -> Result<HashMap<String, Style>> {
    let doc = Document::load_mem(plain).context("lecture du document")?;
    Ok(names(&doc).into_iter().filter_map(|(name, id)| Some((name, Style::of(&doc, crate::formedit::widgets_of(&doc, id)[0])?))).collect())
}

/// Code-barres dont la valeur vient de changer.
#[derive(Debug, Clone)]
pub struct Changed {
    pub page: i32,
    pub index: i32,
    pub name: String,
    pub value: String,
}

/// Le champ est-il un code-barres ?
pub(crate) fn is_barcode(b: &dyn PdfiumLibraryBindings, annot: FPDF_ANNOTATION) -> bool {
    unsafe { b.FPDFAnnot_HasKey(annot, "PMD") != 0 }
}

/// Refait l'apparence d'un code-barres dans le document ouvert.
pub fn redraw(doc: &PdfDocument, c: &Changed, style: &Style) -> Result<Option<Problem>> {
    let b = raw_bindings();
    let page = doc.pages().get(c.page).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let a = crate::fill::get_annot(b, page.raw_handle(), c.index).context("champ introuvable")?;
    let (l, bt, r, t) = crate::fill::rect_of(b, a.h).context("champ sans position")?;
    let (cw, ch) = (r - l, t - bt);
    let (w, h) = if style.turn % 2 == 1 { (ch, cw) } else { (cw, ch) };
    let (code, problem) = style.draw(&c.value, w, h);
    let m = turned(style.turn, cw, ch);
    let all = format!("q {} {} {} {} {:.3} {:.3} cm {code} Q", m[0], m[1], m[2], m[3], m[4] + l, m[5] + bt);
    let wide: Vec<u16> = all.encode_utf16().chain([0]).collect();
    if unsafe { b.FPDFAnnot_SetAP(a.h, 0, wide.as_ptr()) } == 0 {
        anyhow::bail!("apparence refusée");
    }
    Ok(problem)
}

/// Valeur d'un code-barres, écrite sans passer par la saisie : PDFium la dessinerait en toutes lettres.
pub(crate) fn set_value(doc: &PdfDocument, page: i32, index: i32, value: &str) -> Result<()> {
    let b = raw_bindings();
    let page = doc.pages().get(page).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let a = crate::fill::get_annot(b, page.raw_handle(), index).context("champ introuvable")?;
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    if unsafe { b.FPDFAnnot_SetStringValue(a.h, "V", wide.as_ptr()) } == 0 {
        anyhow::bail!("valeur refusée");
    }
    Ok(())
}

/* ------------------------------------------------------------------ réglages (lopdf) */

fn script_of(doc: &Document, widget: ObjectId) -> Option<String> {
    let aa = dict_at(doc, Some(&inherited(doc, widget, b"AA")?))?;
    let js = dict_at(doc, aa.get(b"C").ok())?;
    let js = js.get(b"JS").ok().and_then(|j| doc.dereference(j).ok())?.1;
    match js {
        Object::Stream(s) => Some(text(doc, &Object::string_literal(s.decompressed_content().unwrap_or_else(|_| s.content.clone())))),
        o => Some(text(doc, o)),
    }
}

/// Réglages du code-barres (le champ porte /PMD).
pub(crate) fn settings(doc: &Document, widget: ObjectId) -> Barcode {
    let symbology = Style::of(doc, widget).map(|s| s.symbology).unwrap_or_default();
    let (mut fields, mut with, mut foreign, mut fixed) = (Vec::new(), true, false, None);
    match script_of(doc, widget).filter(|s| !s.trim().is_empty()) {
        Some(s) => match Barcode::parse(&s) {
            Some(p) => (fields, with) = p,
            None => foreign = true,
        },
        None => fixed = Some(inherited(doc, widget, b"V").map(|v| text(doc, &v)).unwrap_or_default()),
    }
    Barcode { symbology, fixed, fields, names: with, foreign, available: Vec::new() }
}

/// Écrit les réglages dans un champ. `content` faux : seulement la sorte de code.
pub(crate) fn set_settings(doc: &mut Document, field: ObjectId, b: &Barcode, content: bool) -> Result<()> {
    let old = dict_at(doc, inherited(doc, field, b"PMD").as_ref()).unwrap_or_default();
    let ecc = match b.symbology {
        Symbology::Qr => 1,
        _ => 5,
    };
    let mut pmd = Dictionary::new();
    pmd.set("Type", "PaperMetaData");
    pmd.set("Version", 1);
    let name = match b.symbology {
        Symbology::Qr => "QRCode",
        Symbology::Pdf417 => "PDF417",
        Symbology::DataMatrix => "DataMatrix",
    };
    for (key, value) in [("Symbology", Object::from(name)), ("Resolution", 300.into()), ("XSymWidth", 4.into()), ("XSymHeight", if b.symbology == Symbology::Pdf417 { 12 } else { 4 }.into()), ("ECC", ecc.into())] {
        pmd.set(key, value);
    }
    if b.foreign {
        // Le reste des réglages de l'autre logiciel (compression des données…) est gardé.
        for key in [&b"DataPrep"[..], b"Caption"] {
            if let Ok(v) = old.get(key) {
                pmd.set(key, v.clone());
            }
        }
    }
    let script = b.script();
    let d = doc.get_dictionary_mut(field)?;
    d.set("PMD", pmd);
    if b.foreign || !content {
        return Ok(());
    }
    match &b.fixed {
        Some(v) => {
            d.remove(b"AA");
            d.set("V", text_string(v));
        }
        None => d.set("AA", dictionary! { "C" => dictionary! { "S" => "JavaScript", "JS" => text_string(&script) } }),
    }
    Ok(())
}

/// Un champ a changé de nom : les codes-barres qui le citent suivent.
pub(crate) fn rename(doc: &mut Document, old: &str, new: &str) -> Result<()> {
    for id in all(doc) {
        let mut b = settings(doc, id);
        if !b.foreign && b.fields.iter().any(|f| f == old) {
            b.fields.iter_mut().filter(|f| *f == old).for_each(|f| *f = new.to_string());
            set_settings(doc, id, &b, true)?;
        }
    }
    Ok(())
}

/// Champs code-barres du document.
fn all(doc: &Document) -> Vec<ObjectId> {
    names(doc).into_values().filter(|id| inherited(doc, *id, b"PMD").is_some()).collect()
}

/// Recalcule et redessine les codes-barres du document après un changement de ses champs. `typed` :
/// valeurs en cours de réécriture, qui ne sont plus dans le document. `moved` : champs à redessiner même
/// sans changement. Renvoie ceux qui ne se liront pas.
pub(crate) fn refresh(doc: &mut Document, typed: &HashMap<ObjectId, String>, moved: &HashSet<ObjectId>) -> Result<Vec<Unread>> {
    let codes = all(doc);
    if codes.is_empty() {
        return Ok(Vec::new());
    }
    let fields = names(doc);
    let value = |doc: &Document, id: ObjectId| typed.get(&id).cloned().unwrap_or_else(|| inherited(doc, id, b"V").map(|v| text(doc, &v)).unwrap_or_default());
    let mut order: Vec<ObjectId> = codes.clone();
    order.sort_unstable();
    let mut out = Vec::new();
    for id in order {
        let b = settings(doc, id);
        let old = value(doc, id);
        let new = if b.foreign || b.fixed.is_some() { old.clone() } else { content(&b.fields, b.names, |f| fields.get(f).map(|id| value(doc, *id))) };
        if new == old && !moved.contains(&id) {
            continue;
        }
        doc.get_dictionary_mut(id)?.set("V", text_string(&new));
        for w in crate::formedit::widgets_of(doc, id) {
            let Some(style) = Style::of(doc, w) else { continue };
            if let Some(problem) = crate::formedit::draw_code(doc, w, &style, &new)? {
                out.push(Unread { name: crate::formedit::full_name(doc, field_of(doc, w)), problem });
            }
        }
    }
    Ok(out)
}

/// Code-barres qui ne se lira pas.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unread {
    pub name: String,
    pub problem: Problem,
}
