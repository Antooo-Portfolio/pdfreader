//! Polices ajoutées à un document quand celle d'origine n'a pas les lettres voulues.
//!
//! Dans l'ordre : la même police si elle est installée sur l'ordinateur (l'œil ne voit pas la
//! différence), une police standard proche si elle suffit (rien à intégrer), sinon une police proche
//! de Windows. Une police intégrée ne l'est qu'avec les lettres employées : les autres dessins sont
//! vidés, leurs numéros ne changent pas.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lopdf::{Dictionary, Document, Object, Stream, dictionary};

use crate::pagetext::{Family, TextStyle, standard_encodable, standard_font};

/// Tables gardées dans le fichier de police d'un PDF (ISO 32000-1, 9.9).
const KEPT: [&[u8; 4]; 10] = [b"cvt ", b"fpgm", b"glyf", b"head", b"hhea", b"hmtx", b"loca", b"maxp", b"prep", b"OS/2"];

fn u16_at(t: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(t.get(at..at + 2)?.try_into().ok()?))
}
fn i16_at(t: &[u8], at: usize) -> Option<i16> {
    u16_at(t, at).map(|v| v as i16)
}
fn u32_at(t: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(t.get(at..at + 4)?.try_into().ok()?))
}

/// Police TrueType, table par table.
#[derive(Clone)]
pub(crate) struct Sfnt {
    name: String,
    tables: BTreeMap<[u8; 4], Vec<u8>>,
}

impl Sfnt {
    fn table(&self, tag: &[u8; 4]) -> &[u8] {
        self.tables.get(tag).map_or(&[], |t| t.as_slice())
    }

    fn units(&self) -> f64 {
        u16_at(self.table(b"head"), 18).filter(|u| *u > 0).map_or(1000.0, f64::from)
    }

    /// Son éditeur permet-il de la joindre à un document, réduite aux lettres employées ?
    fn embeddable(&self) -> bool {
        // OS/2 fsType : 2 = interdite, 0x100 = pas de sous-ensemble, 0x200 = bitmaps seulement.
        u16_at(self.table(b"OS/2"), 8).is_some_and(|f| f & 0xF != 2 && f & 0x300 == 0)
    }

    /// Numéro du dessin d'un caractère.
    pub fn glyph(&self, c: char) -> Option<u16> {
        let cmap = self.table(b"cmap");
        let c = c as u32;
        let n = u16_at(cmap, 2)?;
        for i in 0..usize::from(n) {
            let (platform, encoding) = (u16_at(cmap, 4 + i * 8)?, u16_at(cmap, 6 + i * 8)?);
            if !(platform == 0 || (platform == 3 && matches!(encoding, 1 | 10))) {
                continue;
            }
            let t = cmap.get(u32_at(cmap, 8 + i * 8)? as usize..)?;
            let found = match u16_at(t, 0)? {
                4 => Self::format4(t, c),
                12 => Self::format12(t, c),
                _ => None,
            };
            if let Some(g) = found.filter(|g| *g != 0) {
                return Some(g);
            }
        }
        None
    }

    fn format4(t: &[u8], c: u32) -> Option<u16> {
        let c = u16::try_from(c).ok()?;
        let n = usize::from(u16_at(t, 6)? / 2);
        let k = (0..n).find(|k| u16_at(t, 14 + k * 2).is_some_and(|end| end >= c))?;
        let start = u16_at(t, 16 + (n + k) * 2)?;
        if start > c {
            return None;
        }
        let delta = u16_at(t, 16 + (2 * n + k) * 2)?;
        let at = 16 + (3 * n + k) * 2;
        match u16_at(t, at)? {
            0 => Some(c.wrapping_add(delta)),
            r => match u16_at(t, at + usize::from(r) + usize::from(c - start) * 2)? {
                0 => None,
                g => Some(g.wrapping_add(delta)),
            },
        }
    }

    fn format12(t: &[u8], c: u32) -> Option<u16> {
        (0..u32_at(t, 12)? as usize).map_while(|i| Some((u32_at(t, 16 + i * 12)?, u32_at(t, 20 + i * 12)?, u32_at(t, 24 + i * 12)?))).find(|(a, b, _)| (*a..=*b).contains(&c)).and_then(|(a, _, g)| u16::try_from(g + c - a).ok())
    }

    /// Largeur d'un dessin, en millièmes de la taille.
    pub fn advance(&self, g: u16) -> f64 {
        let n = usize::from(u16_at(self.table(b"hhea"), 34).unwrap_or(1)).max(1);
        f64::from(u16_at(self.table(b"hmtx"), usize::from(g).min(n - 1) * 4).unwrap_or(0)) * 1000.0 / self.units()
    }

    /// Place d'un dessin dans la table « glyf ».
    fn outline(&self, g: u16) -> Option<&[u8]> {
        let loca = self.table(b"loca");
        let g = usize::from(g);
        let (a, b) = if i16_at(self.table(b"head"), 50)? == 0 {
            (usize::from(u16_at(loca, g * 2)?) * 2, usize::from(u16_at(loca, g * 2 + 2)?) * 2)
        } else {
            (u32_at(loca, g * 4)? as usize, u32_at(loca, g * 4 + 4)? as usize)
        };
        self.table(b"glyf").get(a..b)
    }

    /// Dessins dont un dessin composé est fait (une lettre accentuée : la lettre et l'accent).
    fn parts(&self, g: u16) -> Vec<u16> {
        let Some(o) = self.outline(g).filter(|o| i16_at(o, 0).is_some_and(|n| n < 0)) else { return Vec::new() };
        let (mut at, mut out) = (10, Vec::new());
        while let (Some(flags), Some(g)) = (u16_at(o, at), u16_at(o, at + 2)) {
            out.push(g);
            at += 4 + if flags & 1 != 0 { 4 } else { 2 };
            at += if flags & 8 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 };
            if flags & 0x20 == 0 {
                break;
            }
        }
        out
    }

    /// Fichier de police réduit aux dessins `glyphs` ; les numéros ne changent pas.
    fn subset(&self, glyphs: &BTreeSet<u16>) -> Option<Vec<u8>> {
        let mut keep: BTreeSet<u16> = BTreeSet::from([0]);
        let mut todo: Vec<u16> = glyphs.iter().copied().collect();
        while let Some(g) = todo.pop() {
            if keep.insert(g) {
                todo.extend(self.parts(g));
            }
        }
        let count = u16_at(self.table(b"maxp"), 4)?;
        let (mut glyf, mut loca) = (Vec::new(), Vec::new());
        for g in 0..count {
            loca.extend((glyf.len() as u32).to_be_bytes());
            if keep.contains(&g) {
                glyf.extend_from_slice(self.outline(g)?);
                glyf.resize(glyf.len().next_multiple_of(4), 0);
            }
        }
        loca.extend((glyf.len() as u32).to_be_bytes());
        let mut t = self.tables.clone();
        t.retain(|k, _| KEPT.contains(&k));
        t.insert(*b"glyf", glyf);
        t.insert(*b"loca", loca);
        let head = t.get_mut(b"head")?;
        head.get_mut(8..12)?.fill(0);
        head.get_mut(50..52)?.copy_from_slice(&[0, 1]);
        let metrics = usize::from(u16_at(self.table(b"hhea"), 34)?);
        let hmtx = t.get_mut(b"hmtx")?;
        for g in (0..count).filter(|g| !keep.contains(g)) {
            // Au-delà des largeurs, la table n'a plus que des marges ; la dernière largeur sert à tous.
            let g = usize::from(g);
            let at = if g + 1 < metrics { g * 4..g * 4 + 4 } else if g >= metrics { metrics * 4 + (g - metrics) * 2..metrics * 4 + (g - metrics) * 2 + 2 } else { continue };
            if let Some(z) = hmtx.get_mut(at) {
                z.fill(0);
            }
        }
        Some(assemble(&t))
    }

    /// Police composite d'un PDF, avec les seules lettres de `text`.
    fn pdf_font(&self, doc: &mut Document, codes: &BTreeMap<u16, char>, file: Vec<u8>) -> Dictionary {
        let scale = 1000.0 / self.units();
        let head = |at| i16_at(self.table(b"head"), at).map_or(0, |v| (f64::from(v) * scale).round() as i64);
        let hhea = |at| i16_at(self.table(b"hhea"), at).map_or(0, |v| (f64::from(v) * scale).round() as i64);
        let style = u16_at(self.table(b"head"), 44).unwrap_or(0);
        // Préfixe de sous-ensemble tiré des lettres : deux sous-ensembles différents ont deux noms.
        let mut h = codes.keys().fold(0xcbf2_9ce4_8422_2325u64, |h, g| (h ^ u64::from(*g)).wrapping_mul(0x100_0000_01b3));
        let tag: String = (0..6)
            .map(|_| {
                let c = (b'A' + (h % 26) as u8) as char;
                h /= 26;
                c
            })
            .collect();
        let name = format!("{tag}+{}", self.name);
        let compressed = |dict: Dictionary, bytes: Vec<u8>| {
            let mut s = Stream::new(dict, bytes);
            let _ = s.compress();
            Object::Stream(s)
        };
        let len = file.len() as i64;
        let file = doc.add_object(compressed(dictionary! { "Length1" => len }, file));
        let descriptor = doc.add_object(dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => Object::Name(name.clone().into_bytes()),
            "Flags" => 32 | if style & 2 != 0 { 64 } else { 0 },
            "FontBBox" => vec![head(36).into(), head(38).into(), head(40).into(), head(42).into()],
            "ItalicAngle" => if style & 2 != 0 { -12 } else { 0 },
            "Ascent" => hhea(4),
            "Descent" => hhea(6),
            "CapHeight" => hhea(4) * 7 / 9,
            "StemV" => if style & 1 != 0 { 140 } else { 80 },
            "FontFile2" => Object::Reference(file),
        });
        let widths: Vec<Object> = codes.keys().flat_map(|g| [i64::from(*g).into(), Object::Array(vec![Object::Real(self.advance(*g) as f32)])]).collect();
        let cid = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "CIDFontType2",
            "BaseFont" => Object::Name(name.clone().into_bytes()),
            "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
            "FontDescriptor" => Object::Reference(descriptor),
            "CIDToGIDMap" => "Identity",
            "W" => widths,
        });
        let mut map = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo <</Registry (Adobe) /Ordering (UCS) /Supplement 0>> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
        let entries: Vec<_> = codes.iter().collect();
        for part in entries.chunks(100) {
            map += &format!("{} beginbfchar\n", part.len());
            for (g, c) in part {
                let units: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect();
                map += &format!("<{g:04X}> <{units}>\n");
            }
            map += "endbfchar\n";
        }
        map += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
        let unicode = doc.add_object(compressed(Dictionary::new(), map.into_bytes()));
        dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "BaseFont" => Object::Name(name.into_bytes()),
            "Encoding" => "Identity-H",
            "DescendantFonts" => vec![Object::Reference(cid)],
            "ToUnicode" => Object::Reference(unicode),
        }
    }
}

fn assemble(tables: &BTreeMap<[u8; 4], Vec<u8>>) -> Vec<u8> {
    let sum = |b: &[u8]| b.chunks(4).fold(0u32, |s, c| s.wrapping_add(c.iter().enumerate().fold(0, |v, (i, b)| v | u32::from(*b) << (24 - i * 8))));
    let n = tables.len() as u16;
    let power = n.checked_ilog2().unwrap_or(0) as u16;
    let mut out = vec![0, 1, 0, 0];
    for v in [n, 16 << power, power, n * 16 - (16 << power)] {
        out.extend(v.to_be_bytes());
    }
    let mut at = 12 + tables.len() * 16;
    let mut head = 0;
    for (tag, t) in tables {
        if tag == b"head" {
            head = at;
        }
        out.extend_from_slice(tag);
        for v in [sum(t), at as u32, t.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        at += t.len().next_multiple_of(4);
    }
    for t in tables.values() {
        out.extend_from_slice(t);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let fix = 0xB1B0_AFBAu32.wrapping_sub(sum(&out));
    if let Some(h) = out.get_mut(head + 8..head + 12) {
        h.copy_from_slice(&fix.to_be_bytes());
    }
    out
}

/* ---------------------------------------------------------------- polices de Windows */

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Nom de famille, gras et italique d'après le nom de la police dans le PDF (« TimesNewRomanPS-BoldMT »),
/// parmi les familles données. Tout mot inconnu (« Narrow », « Light ») écarte la famille.
fn family_of<'a>(name: &str, families: impl Iterator<Item = &'a String>) -> Option<(&'a String, bool, bool)> {
    let full = squash(name);
    let family = families.filter(|f| !f.starts_with('@') && full.starts_with(&squash(f)) && !squash(f).is_empty()).max_by_key(|f| squash(f).len())?;
    let mut rest = full[squash(family).len()..].to_string();
    let (mut bold, mut italic) = (false, false);
    while !rest.is_empty() {
        let (word, b, i) = [("bold", true, false), ("italic", false, true), ("oblique", false, true), ("regular", false, false), ("psmt", false, false), ("ps", false, false), ("mt", false, false)].into_iter().find(|(w, _, _)| rest.starts_with(w))?;
        (bold, italic) = (bold | b, italic | i);
        rest.drain(..word.len());
    }
    // « Cooper Black » est déjà gras : Windows l'épaissirait encore.
    let own = ["black", "heavy", "bold"].iter().any(|w| squash(family).ends_with(w));
    Some((family, bold && !own, italic))
}

#[cfg(windows)]
mod system {
    use std::collections::BTreeMap;
    use std::sync::OnceLock;

    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::*;

    unsafe extern "system" fn collect(f: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, out: LPARAM) -> i32 {
        let (f, out) = unsafe { (&*f, &mut *(out.0 as *mut Vec<String>)) };
        let end = f.lfFaceName.iter().position(|c| *c == 0).unwrap_or(f.lfFaceName.len());
        out.push(String::from_utf16_lossy(&f.lfFaceName[..end]));
        1
    }

    pub fn families() -> &'static Vec<String> {
        static ALL: OnceLock<Vec<String>> = OnceLock::new();
        ALL.get_or_init(|| {
            let mut out: Vec<String> = Vec::new();
            let any = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
            unsafe {
                let dc = CreateCompatibleDC(None);
                EnumFontFamiliesExW(dc, &any, Some(collect), LPARAM(&raw mut out as isize), 0);
                let _ = DeleteDC(dc);
            }
            out.sort();
            out.dedup();
            out
        })
    }

    /// Tables de la police installée, telles que Windows les donne (recueils .ttc compris).
    pub fn tables(face: &str, bold: bool, italic: bool, wanted: &[&[u8; 4]]) -> BTreeMap<[u8; 4], Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut f = LOGFONTW { lfHeight: -1000, lfWeight: if bold { 700 } else { 400 }, lfItalic: italic.into(), lfCharSet: DEFAULT_CHARSET, ..Default::default() };
        for (to, c) in f.lfFaceName[..31].iter_mut().zip(face.encode_utf16()) {
            *to = c;
        }
        unsafe {
            let dc = CreateCompatibleDC(None);
            let font = CreateFontIndirectW(&f);
            let old = SelectObject(dc, font.into());
            for &tag in wanted {
                let t = u32::from_le_bytes(*tag);
                let n = GetFontData(dc, t, 0, None, 0);
                if n == u32::MAX || n == 0 {
                    continue;
                }
                let mut b = vec![0u8; n as usize];
                if GetFontData(dc, t, 0, Some(b.as_mut_ptr() as _), n) == n {
                    out.insert(*tag, b);
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            let _ = DeleteDC(dc);
        }
        out
    }
}

#[cfg(not(windows))]
mod system {
    use std::collections::BTreeMap;
    pub fn families() -> &'static Vec<String> {
        static NONE: Vec<String> = Vec::new();
        &NONE
    }
    pub fn tables(_: &str, _: bool, _: bool, _: &[&[u8; 4]]) -> BTreeMap<[u8; 4], Vec<u8>> {
        BTreeMap::new()
    }
}

/// Police installée, si elle a vraiment ce style (Windows sait en imiter un) et peut être jointe.
fn installed(face: &str, bold: bool, italic: bool) -> Option<Sfnt> {
    let wanted: Vec<&[u8; 4]> = KEPT.into_iter().chain([b"cmap"]).collect();
    let tables = system::tables(face, bold, italic, &wanted);
    let name = squash_name(face) + match (bold, italic) {
        (false, false) => "",
        (true, false) => "-Bold",
        (false, true) => "-Italic",
        (true, true) => "-BoldItalic",
    };
    let f = Sfnt { name, tables };
    let style = u16_at(f.table(b"head"), 44)?;
    let drawn = !f.table(b"glyf").is_empty() && !f.table(b"loca").is_empty();
    (drawn && (style & 1 != 0) == bold && (style & 2 != 0) == italic && f.embeddable()).then_some(f)
}

/// Police installée de ce nom, en style normal (Windows en donnerait une autre si elle manquait).
pub(crate) fn face_file(face: &str) -> Option<Sfnt> {
    system::families().iter().any(|f| f == face).then(|| installed(face, false, false)).flatten()
}

fn squash_name(face: &str) -> String {
    face.chars().filter(char::is_ascii_alphanumeric).collect()
}

/* ---------------------------------------------------------------- choix */

fn windows_1252(c: char) -> Option<u8> {
    const HIGH: [(char, u8); 27] = [
        ('€', 0x80), ('‚', 0x82), ('ƒ', 0x83), ('„', 0x84), ('…', 0x85), ('†', 0x86), ('‡', 0x87), ('ˆ', 0x88), ('‰', 0x89), ('Š', 0x8A), ('‹', 0x8B), ('Œ', 0x8C), ('Ž', 0x8E), ('‘', 0x91),
        ('’', 0x92), ('“', 0x93), ('”', 0x94), ('•', 0x95), ('–', 0x96), ('—', 0x97), ('˜', 0x98), ('™', 0x99), ('š', 0x9A), ('›', 0x9B), ('œ', 0x9C), ('ž', 0x9E), ('Ÿ', 0x9F),
    ];
    match c as u32 {
        v @ (0x20..=0x7E | 0xA0..=0xFF) => Some(v as u8),
        _ => HIGH.iter().find(|(h, _)| *h == c).map(|(_, b)| *b),
    }
}

/// Police de remplacement : ses codes, et de quoi l'écrire dans le document.
pub(crate) enum Spare {
    Standard(&'static str),
    Embedded { font: Box<Sfnt>, file: Vec<u8>, codes: BTreeMap<u16, char> },
}

impl Spare {
    /// Code d'un caractère (None : absent de la police).
    pub fn code(&self, c: char) -> Option<Vec<u8>> {
        match self {
            Spare::Standard(_) => windows_1252(c).map(|b| vec![b]),
            Spare::Embedded { font, .. } => font.glyph(c).map(|g| g.to_be_bytes().to_vec()),
        }
    }

    pub fn write(self, doc: &mut Document) -> Dictionary {
        match self {
            Spare::Standard(name) => dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name, "Encoding" => "WinAnsiEncoding" },
            Spare::Embedded { font, file, codes } => font.pdf_font(doc, &codes, file),
        }
    }
}

pub(crate) fn reduced(font: Sfnt, text: &BTreeSet<char>) -> Option<Spare> {
    let codes: BTreeMap<u16, char> = text.iter().map(|c| Some((font.glyph(*c)?, *c))).collect::<Option<_>>()?;
    let file = font.subset(&codes.keys().copied().collect())?;
    Some(Spare::Embedded { font: Box::new(font), file, codes })
}

/// Police pour écrire `text` à la place de `name`. `widths` : largeurs (millièmes) de lettres de la
/// police d'origine, pour vérifier que la police installée du même nom est bien la même. Renvoie aussi
/// si c'est elle.
pub(crate) fn spare(name: &str, style: &TextStyle, text: &BTreeSet<char>, widths: &HashMap<char, f64>) -> Option<(Spare, bool)> {
    if let Some((family, bold, italic)) = family_of(name, system::families().iter())
        && let Some(f) = installed(family, bold, italic)
        && widths.iter().all(|(c, w)| f.glyph(*c).is_some_and(|g| (f.advance(g) - w).abs() < 6.0))
        && let Some(s) = reduced(f, text)
    {
        return Some((s, true));
    }
    if text.iter().all(|c| standard_encodable(*c)) {
        return Some((Spare::Standard(standard_font(style)), false));
    }
    let face = match style.family {
        Family::Sans => "Arial",
        Family::Serif => "Times New Roman",
        Family::Mono => "Courier New",
    };
    reduced(installed(face, style.bold, style.italic)?, text).map(|s| (s, false))
}

/* ---------------------------------------------------------------- police pour un autre programme */

/// Police installée qui remplace au mieux celle d'un PDF, et ses mesures (en fraction de la taille).
#[derive(Debug, Clone)]
pub(crate) struct Face {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// Toutes les lettres en capitales.
    pub caps: bool,
    /// Du haut de la ligne à la ligne de base, et hauteur d'une ligne simple.
    pub above: f32,
    pub height: f32,
    /// Part de la hauteur des lettres au-dessus de la ligne de base.
    pub rise: f32,
    /// Largeur des lettres d'origine par rapport à celles-ci.
    pub scale: f32,
    /// Avance des lettres courantes (en fraction de la taille), sans cette échelle.
    pub advances: std::rc::Rc<HashMap<char, f32>>,
}

impl Face {
    pub fn advance(&self, c: char) -> Option<f32> {
        let c = if self.caps { c.to_uppercase().next().unwrap_or(c) } else { c };
        self.advances.get(&c).map(|w| w * self.scale)
    }
}

/// Polices au même dessin ou aux mêmes largeurs, sous un autre nom.
const TWINS: [(&str, &str); 17] = [
    ("helvetica", "Arial"),
    ("liberationsans", "Arial"),
    ("arimo", "Arial"),
    ("nimbussans", "Arial"),
    ("liberationserif", "Times New Roman"),
    ("tinos", "Times New Roman"),
    ("nimbusrom", "Times New Roman"),
    ("times", "Times New Roman"),
    ("liberationmono", "Courier New"),
    ("cousine", "Courier New"),
    ("nimbusmon", "Courier New"),
    ("courier", "Courier New"),
    ("carlito", "Calibri"),
    ("caladea", "Cambria"),
    ("dejavusans", "Verdana"),
    ("symbol", "Symbol"),
    ("wingdings", "Wingdings"),
];

/// Mesures d'une police installée, comme Word les emploie pour l'interligne.
fn measures(family: &str, bold: bool, italic: bool) -> Option<(Sfnt, f32, f32, f32)> {
    let tables = system::tables(family, bold, italic, &[b"head", b"hhea", b"hmtx", b"OS/2", b"cmap"]);
    let f = Sfnt { name: String::new(), tables };
    let (hhea, os2, u) = (f.table(b"hhea"), f.table(b"OS/2"), f.units());
    let (ha, hd, gap) = (i16_at(hhea, 4)?, i16_at(hhea, 6)?, i16_at(hhea, 8)?);
    let win = |at| u16_at(os2, at).map(f64::from);
    let (mut a, mut d) = (win(74).unwrap_or(f64::from(ha)), win(76).unwrap_or(-f64::from(hd)));
    let mut more = (f64::from(gap) - (a + d - (f64::from(ha) - f64::from(hd)))).max(0.0);
    // Bit « USE_TYPO_METRICS ».
    if u16_at(os2, 62).is_some_and(|v| v & 0x80 != 0) {
        (a, d) = (f64::from(i16_at(os2, 68)?), -f64::from(i16_at(os2, 70)?));
        more = f64::from(i16_at(os2, 72)?).max(0.0);
    }
    if a + d <= 0.0 {
        return None;
    }
    Some((f, ((a + more) / u) as f32, ((a + d + more) / u) as f32, (a / (a + d)) as f32))
}

/// Écart entre les largeurs `widths` (millièmes) et celles de la police : rapport moyen, dispersion.
fn compare(f: &Sfnt, widths: &HashMap<char, f64>) -> Option<(f64, f64)> {
    let both: Vec<(f64, f64)> = widths.iter().filter_map(|(c, w)| Some((*w, f.advance(f.glyph(*c)?)))).filter(|(_, b)| *b > 0.0).collect();
    if both.is_empty() || both.len() * 2 < widths.len() {
        return None;
    }
    let (a, b) = both.iter().fold((0.0, 0.0), |s, w| (s.0 + w.0, s.1 + w.1));
    let ratio = a / b;
    Some((ratio, both.iter().map(|(a, b)| (a - b * ratio).abs()).sum::<f64>() / a))
}

/// Police à demander à un traitement de texte pour un texte écrit avec `name` dans le PDF.
/// `widths` : largeurs (millièmes) de ses lettres. `look` : ses minuscules sont des capitales, son trait
/// est très noir.
pub(crate) fn face(name: &str, style: &TextStyle, widths: &HashMap<char, f64>, look: (bool, bool)) -> Face {
    // Les vieilles polices en points de Windows ne servent qu'à l'écran.
    const DOTS: [&str; 9] = ["Courier", "Fixedsys", "Modern", "MS Sans Serif", "MS Serif", "Roman", "Script", "Small Fonts", "System"];
    let all: Vec<String> = system::families().iter().filter(|f| !DOTS.contains(&f.as_str())).cloned().collect();
    let full = squash(name);
    let has = |f: &str| all.iter().any(|a| a == f);
    let made = |family: &str, widths: &HashMap<char, f64>, bold: bool, italic: bool| -> Option<(Face, f64)> {
        let (f, above, height, rise) = measures(family, bold, italic)?;
        let usual = (' '..='~').chain('\u{a0}'..='\u{17f}').chain("–—‘’“”…•€™œŒ".chars());
        let advances = std::rc::Rc::new(usual.filter_map(|c| Some((c, (f.advance(f.glyph(c)?) / 1000.0) as f32))).collect());
        let (ratio, spread) = compare(&f, widths).unwrap_or(if widths.is_empty() { (1.0, 0.0) } else { (1.0, 1.0) });
        Some((Face { family: family.into(), bold, italic, caps: false, above, height, rise, scale: ratio.clamp(0.6, 1.6) as f32, advances }, spread + (ratio - 1.0).abs() * 0.5))
    };
    // La même, installée ; sinon une jumelle.
    if let Some((family, b, i)) = family_of(name, all.iter())
        && let Some((face, _)) = made(family, widths, b || (style.bold && !full.contains("semibold") && !["black", "heavy", "bold"].iter().any(|w| squash(family).ends_with(w))), i || style.italic)
    {
        return face;
    }
    if let Some((_, twin)) = TWINS.iter().find(|(n, t)| full.starts_with(n) && has(t))
        && let Some((face, _)) = made(twin, widths, style.bold, style.italic)
    {
        return face;
    }
    // La même dans une autre graisse, puis la plus proche par ses largeurs.
    let plain = ["semibold", "demibold", "extrabold", "ultrabold", "medium", "extralight", "ultralight", "light", "thin", "black", "heavy", "book"].iter().fold(full.clone(), |s, w| s.replace(w, ""));
    if let Some((family, _, _)) = family_of(&plain, all.iter())
        && let Some((face, _)) = made(family, widths, style.bold, style.italic)
    {
        return face;
    }
    let likely: &[&str] = match style.family {
        Family::Sans => &["Arial", "Calibri", "Segoe UI", "Verdana", "Tahoma", "Trebuchet MS", "Aptos", "Arial Narrow", "Bahnschrift"],
        Family::Serif => &["Times New Roman", "Georgia", "Cambria", "Garamond", "Palatino Linotype", "Book Antiqua"],
        Family::Mono => &["Courier New", "Consolas", "Lucida Console"],
    };
    // Une graisse légère ou un demi-gras ont leur propre famille sous Windows.
    let weighted: &[&str] = match style.family {
        Family::Sans if ["light", "thin"].iter().any(|w| full.contains(w)) => &["Segoe UI Light", "Calibri Light"],
        Family::Sans if ["semibold", "demibold"].iter().any(|w| full.contains(w)) => &["Segoe UI Semibold"],
        _ => &[],
    };
    let likely: Vec<&str> = if weighted.iter().any(|f| has(f)) { weighted.to_vec() } else { likely.to_vec() };
    let (caps, dark) = look;
    let upper: HashMap<char, f64> = widths.iter().map(|(c, w)| (c.to_ascii_uppercase(), *w)).collect();
    let widths = if caps { &upper } else { widths };
    let likely = if dark && matches!(style.family, Family::Sans) && !["Arial Black", "Impact"].iter().any(|f| !has(f)) { vec!["Arial Black", "Impact", "Arial"] } else { likely };
    likely
        .iter()
        .filter(|f| has(f))
        .filter_map(|f| made(f, widths, style.bold || (dark && !matches!(*f, "Arial Black" | "Impact")), style.italic))
        .map(|(f, d)| (Face { caps, ..f }, d))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(f, _)| f)
        .unwrap_or(Face { family: likely[0].into(), bold: style.bold, italic: style.italic, caps: false, above: 0.93, height: 1.15, rise: 0.8, scale: 1.0, advances: Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_subsets() {
        let all: Vec<String> = ["Arial", "Arial Narrow", "Times New Roman", "Calibri", "Calibri Light"].map(String::from).to_vec();
        let of = |n: &str| family_of(n, all.iter()).map(|(f, b, i)| (f.as_str(), b, i));
        assert_eq!(of("TimesNewRomanPS-BoldItalicMT"), Some(("Times New Roman", true, true)));
        assert_eq!(of("ArialMT"), Some(("Arial", false, false)));
        assert_eq!(of("ArialNarrow-Bold"), Some(("Arial Narrow", true, false)));
        assert_eq!(of("Calibri-Light"), Some(("Calibri Light", false, false)));
        assert_eq!(of("Arial-Black"), None);
        assert_eq!(of("Helvetica"), None);
        let Some(f) = installed("Arial", false, false) else {
            eprintln!("Arial absente : test ignoré");
            return;
        };
        let g = f.glyph('é').unwrap();
        assert!((f.advance(g) - 556.0).abs() < 1.0);
        assert!(f.glyph('A').is_some() && f.glyph('\u{E123}').is_none());
        let file = f.subset(&BTreeSet::from([g])).unwrap();
        assert!(file.len() < f.table(b"glyf").len() / 4, "{}", file.len());
        assert_eq!(file.chunks(4).fold(0u32, |s, c| s.wrapping_add(u32::from_be_bytes(c.try_into().unwrap()))), 0xB1B0_AFBA);
    }
}
