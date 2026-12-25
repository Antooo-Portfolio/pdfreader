//! Phase 2, « Créer un PDF » : pages blanches, ou pages de texte (presse-papiers). Le texte est mis
//! en page ici (retours à la ligne, tabulations, sauts de page) et écrit avec des polices de Windows
//! réduites aux lettres employées : le fichier s'affiche pareil partout, et son texte se cherche et
//! se copie. Un caractère absent de la police choisie est pris dans une autre police installée.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result, bail};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::embed::{self, Sfnt, Spare};
use crate::pagetext::Family;

/// Texte accepté, en caractères (environ 350 pages pleines).
pub const MAX_TEXT: usize = 1_000_000;
pub const MAX_PAGES: i32 = 1000;

/// Pages d'un texte : taille et marge en points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextPageOptions {
    pub width: f32,
    pub height: f32,
    pub margin: f32,
    pub family: Family,
    pub size: f32,
}

pub struct TextPdf {
    pub bytes: Vec<u8>,
    pub pages: usize,
    /// Caractères qu'aucune police de l'ordinateur ne sait écrire (remplacés par « ? »).
    pub missing: usize,
}

/// Ajoute `count` pages blanches à la fin.
pub fn blank_pages(doc: &PdfDocument, count: i32, width: f32, height: f32) -> Result<()> {
    if !(1..=MAX_PAGES).contains(&count) {
        bail!("nombre de pages refusé");
    }
    for _ in 0..count {
        crate::pages::insert_blank(doc, doc.pages().len(), width, height)?;
    }
    Ok(())
}

/// Espaces où la ligne ne doit pas être coupée.
fn glue(c: char) -> bool {
    matches!(c, '\u{a0}' | '\u{202f}' | '\u{2007}')
}

/// Écritures sans espaces : la ligne se coupe entre deux caractères.
fn ideograph(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x2FDF | 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF)
}

/// Texte prêt à être mis en lignes : fins de ligne unifiées, caractères invisibles retirés.
fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\r' | '\u{b}' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\n'),
            '\n' | '\t' | '\u{c}' => Some(c),
            // Tiret insécable : absent de beaucoup de polices.
            '\u{2011}' => Some('-'),
            // Puces de Word (police Symbol ou Wingdings), copiées telles quelles.
            '\u{f0b7}' => Some('•'),
            '\u{f0a7}' => Some('▪'),
            '\u{f0d8}' => Some('➢'),
            '\u{f0fc}' => Some('✓'),
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' => None,
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// Coupe un paragraphe en lignes (début et fin, en caractères). `step` : place prise par un caractère
/// posé à une abscisse. Les espaces de fin de ligne peuvent dépasser, ils ne se voient pas.
fn wrap(line: &[char], width: f32, step: impl Fn(char, f32) -> f32) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut start, mut cut, mut x) = (0, 0, 0f32);
    let mut i = 0;
    while i < line.len() {
        let c = line[i];
        let blank = c.is_whitespace() && !glue(c);
        // Une ponctuation fermante ne commence pas une ligne.
        if ideograph(c) && !"、。，．：；！？」』）】〉》・ー".contains(c) {
            cut = i;
        }
        let w = step(c, x);
        if !blank && i > start && x + w > width {
            let to = if cut > start { cut } else { i };
            out.push((start, to));
            start = to;
            cut = to;
            x = line[start..i].iter().fold(0.0, |x, c| x + step(*c, x));
            continue;
        }
        x += w;
        i += 1;
        let next = |ok: fn(char) -> bool| line.get(i).is_some_and(|n| ok(*n));
        if blank || (matches!(c, '-' | '–' | '—' | '/') && next(char::is_alphabetic)) || (ideograph(c) && next(|n| n.is_alphanumeric() && !ideograph(n))) {
            cut = i;
        }
    }
    out.push((start, line.len()));
    out
}

/// Polices où chercher un caractère, dans l'ordre.
fn faces(family: Family, text: &BTreeSet<char>) -> Vec<&'static str> {
    let main = match family {
        Family::Sans => "Arial",
        Family::Serif => "Times New Roman",
        Family::Mono => "Courier New",
    };
    let has = |r: std::ops::RangeInclusive<char>| text.range(r).next().is_some();
    // Un même idéogramme se dessine autrement en japonais, en chinois et en coréen.
    let asia: [&str; 7] = if has('\u{3040}'..='\u{30ff}') {
        ["Yu Gothic", "MS Gothic", "Microsoft YaHei", "SimSun", "Microsoft JhengHei", "Malgun Gothic", "Gulim"]
    } else if has('\u{ac00}'..='\u{d7a3}') {
        ["Malgun Gothic", "Gulim", "Microsoft YaHei", "SimSun", "Microsoft JhengHei", "Yu Gothic", "MS Gothic"]
    } else {
        ["Microsoft YaHei", "SimSun", "Microsoft JhengHei", "Yu Gothic", "MS Gothic", "Malgun Gothic", "Gulim"]
    };
    [main, "Arial", "Segoe UI", "Segoe UI Symbol"].into_iter().chain(asia).chain(["Segoe UI Emoji", "Nirmala UI", "Leelawadee UI", "Ebrima", "Gadugi", "Sylfaen"]).collect()
}

/// Caractère écrit : police (rang), largeur en millièmes.
#[derive(Clone, Copy)]
struct Ink {
    font: usize,
    shown: char,
    advance: f64,
}

/// Polices retenues pour un texte, et caractères qu'aucune ne sait écrire.
struct Inks {
    ink: HashMap<char, Ink>,
    fonts: Vec<Sfnt>,
    missing: BTreeSet<char>,
}

/// Cherche chaque caractère du texte dans les polices installées.
fn inks(text: &BTreeSet<char>, family: Family) -> Result<Inks> {
    let mut fonts: Vec<Sfnt> = Vec::new();
    let mut found: HashMap<char, Ink> = HashMap::new();
    // Un caractère à usage privé n'a de sens que dans sa police d'origine : ailleurs, c'est un autre dessin.
    let private = |c: &char| matches!(*c as u32, 0xE000..=0xF8FF | 0xF0000..);
    let mut left: Vec<char> = text.iter().copied().filter(|c| *c != '\t' && !private(c)).chain([' ', '?']).collect();
    let mut tried: Vec<&str> = Vec::new();
    for face in faces(family, text) {
        if left.is_empty() {
            break;
        }
        if tried.contains(&face) {
            continue;
        }
        tried.push(face);
        let Some(font) = embed::face_file(face) else { continue };
        let rank = fonts.len();
        let before = left.len();
        left.retain(|c| {
            let shown = if glue(*c) || c.is_whitespace() { ' ' } else { *c };
            let Some(g) = font.glyph(shown) else { return true };
            found.insert(*c, Ink { font: rank, shown, advance: font.advance(g) });
            false
        });
        if left.len() < before {
            fonts.push(font);
        }
    }
    let unknown = *found.get(&'?').context("font_missing")?;
    let missing: BTreeSet<char> = left.into_iter().chain(text.iter().copied().filter(private)).collect();
    for c in &missing {
        found.insert(*c, unknown);
    }
    Ok(Inks { ink: found, fonts, missing })
}

/// Met un texte en pages.
pub fn text_pdf(text: &str, o: &TextPageOptions) -> Result<TextPdf> {
    if text.chars().count() > MAX_TEXT {
        bail!("text_too_long");
    }
    let text = clean(text);
    if text.trim().is_empty() {
        bail!("text_empty");
    }
    let (width, height) = (o.width.clamp(72.0, 14400.0), o.height.clamp(72.0, 14400.0));
    let margin = o.margin.clamp(0.0, width.min(height) / 3.0);
    let size = o.size.clamp(4.0, 72.0);
    let letters: BTreeSet<char> = text.chars().filter(|c| !matches!(c, '\n' | '\u{c}')).collect();
    let Inks { ink, fonts, missing } = inks(&letters, o.family)?;
    let advance = |c: char| ink.get(&c).map_or(0.0, |i| i.advance as f32 * size / 1000.0);
    // Tabulations tous les demi-pouces.
    const TAB: f32 = 36.0;
    let step = |c: char, x: f32| if c == '\t' { ((x / TAB + 0.01).floor() + 1.0) * TAB - x } else { advance(c) };

    // Lignes de chaque page.
    let leading = size * 1.25;
    let rows = (((height - 2.0 * margin) / leading + 0.001).floor() as usize).max(1);
    let mut pages: Vec<Vec<Vec<char>>> = Vec::new();
    for sheet in text.trim_end().split('\u{c}') {
        let mut lines: Vec<Vec<char>> = Vec::new();
        for paragraph in sheet.split('\n') {
            let chars: Vec<char> = paragraph.chars().collect();
            lines.extend(wrap(&chars, width - 2.0 * margin, step).into_iter().map(|(a, b)| chars[a..b].to_vec()));
        }
        pages.extend(lines.chunks(rows).map(<[_]>::to_vec));
    }

    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let mut names = Dictionary::new();
    let mut spares: Vec<Spare> = Vec::new();
    let mut used: Vec<BTreeSet<char>> = vec![BTreeSet::new(); fonts.len()];
    for i in letters.iter().filter_map(|c| ink.get(c)) {
        used[i.font].insert(i.shown);
    }
    for (font, chars) in fonts.into_iter().zip(&used) {
        spares.push(embed::reduced(font, chars).context("font_missing")?);
    }
    let mut kids: Vec<Object> = Vec::new();
    let codes: HashMap<char, Vec<u8>> = letters.iter().filter_map(|c| ink.get(c).and_then(|i| Some((*c, spares[i.font].code(i.shown)?)))).collect();
    let count = pages.len();
    let resources = doc.new_object_id();
    for page in &pages {
        let mut ops = vec![Operation::new("BT", vec![])];
        let mut current = usize::MAX;
        for (row, line) in page.iter().enumerate() {
            let y = height - margin - size * 0.92 - leading * row as f32;
            // Morceaux de la ligne : même police, sans tabulation (police, abscisse, codes).
            let mut parts: Vec<(usize, f32, Vec<u8>)> = Vec::new();
            let (mut x, mut fresh) = (0f32, true);
            let end = line.iter().rposition(|c| !c.is_whitespace()).map_or(0, |e| e + 1);
            for &c in &line[..end] {
                if let (Some(i), Some(code)) = (ink.get(&c), codes.get(&c)) {
                    if fresh || parts.last().is_some_and(|p| p.0 != i.font) {
                        parts.push((i.font, x, Vec::new()));
                    }
                    if let Some(p) = parts.last_mut() {
                        p.2.extend(code);
                    }
                }
                fresh = c == '\t';
                x += step(c, x);
            }
            for (font, x, bytes) in parts {
                if font != current {
                    ops.push(Operation::new("Tf", vec![Object::Name(format!("F{font}").into_bytes()), Object::Real(size)]));
                    current = font;
                }
                ops.push(Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), Object::Real(margin + x), Object::Real(y)]));
                ops.push(Operation::new("Tj", vec![Object::String(bytes, lopdf::StringFormat::Hexadecimal)]));
            }
        }
        ops.push(Operation::new("ET", vec![]));
        let mut s = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
        let _ = s.compress();
        let contents = doc.add_object(s);
        kids.push(Object::Reference(doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => root,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(width), Object::Real(height)],
            "Resources" => resources,
            "Contents" => contents,
        })));
    }
    for (i, s) in spares.into_iter().enumerate() {
        let f = s.write(&mut doc);
        names.set(format!("F{i}"), doc.add_object(f));
    }
    doc.objects.insert(resources, dictionary! { "Font" => names }.into());
    doc.objects.insert(root, dictionary! { "Type" => "Pages", "Count" => count as i64, "Kids" => kids }.into());
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    doc.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(TextPdf { bytes, pages: count, missing: text.chars().filter(|c| missing.contains(c)).count() })
}
