//! Retouche du contenu des pages sans les faire réécrire par PDFium.
//!
//! PDFium perd ce qu'il ne sait pas réécrire quand il régénère une page (dégradés, motifs, masques,
//! images en ligne). Ici, chaque dessin reçoit un numéro (contenu marqué) dans une copie temporaire,
//! que PDFium lit : il dit ainsi quel objet vient de quels octets. Seuls ces octets sont ensuite
//! changés dans le vrai contenu. Un groupe (Form XObject) à retoucher est d'abord copié : les autres
//! endroits qui l'emploient ne changent pas.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, EncryptionState, LoadOptions, Object, ObjectId, Stream};
use pdfium_render::prelude::*;

use crate::content::{self, Kind, Matrix, Op, Scan, cm, invert, mul, num, scan_from};

const TEXT_OBJECT: i32 = 1;
const FORM_OBJECT: i32 = 5;
/// Limite entre les flux d'une page, le temps de la retouche (commentaire PDF).
const CUT: &[u8] = b"\n%PDFReader-cut\n";
const TAG: &str = "PRtag";
/// Police des sondes de position.
const PROBE: &str = "PRprobe";

/* ---------------------------------------------------------------- pages (lopdf) */

/// Dictionnaire (copie) désigné par une valeur, directe ou par référence.
pub(crate) fn dict_at(doc: &Document, o: Option<&Object>) -> Option<Dictionary> {
    match o? {
        Object::Dictionary(d) => Some(d.clone()),
        Object::Reference(r) => doc.get_dictionary(*r).ok().cloned(),
        _ => None,
    }
}

/// Ressources de la page (héritées comprises), copiées : la page aura les siennes.
pub(crate) fn resources(doc: &Document, page: ObjectId) -> Dictionary {
    let mut id = page;
    for _ in 0..64 {
        let Ok(d) = doc.get_dictionary(id) else { break };
        if let Some(r) = dict_at(doc, d.get(b"Resources").ok()) {
            return r;
        }
        match d.get(b"Parent").and_then(|p| p.as_reference()) {
            Ok(p) => id = p,
            Err(_) => break,
        }
    }
    Dictionary::new()
}

pub(crate) fn decoded(s: &Stream) -> Result<Vec<u8>> {
    if s.dict.has(b"Filter") { s.decompressed_content().context("contenu de la page illisible") } else { Ok(s.content.clone()) }
}

/// Contenu d'une page : ses flux décodés, dans l'ordre.
pub(crate) struct Parts(Vec<(ObjectId, Vec<u8>)>);

impl Parts {
    pub fn read(doc: &Document, page: ObjectId) -> Result<Parts> {
        let mut ids: Vec<Object> = match doc.get_dictionary(page)?.get(b"Contents") {
            Ok(Object::Array(a)) => a.clone(),
            Ok(o) => vec![o.clone()],
            Err(_) => Vec::new(),
        };
        if let [Object::Reference(r)] = ids[..]
            && let Ok(Object::Array(a)) = doc.get_object(r)
        {
            ids = a.clone();
        }
        let mut out = Vec::new();
        for o in ids {
            let Ok(r) = o.as_reference() else { continue };
            let Ok(s) = doc.get_object(r).and_then(|o| o.as_stream()) else { continue };
            out.push((r, decoded(s)?));
        }
        Ok(Parts(out))
    }

    /// Flux mis bout à bout, séparés par une marque que `write` retrouve.
    pub fn joined(&self) -> Vec<u8> {
        self.0.iter().map(|(_, b)| b.as_slice()).collect::<Vec<_>>().join(CUT)
    }

    /// Écrit le contenu retouché. Les flux inchangés restent les mêmes objets : ce que PDFReader a
    /// ajouté à la page dans son propre flux y reste.
    pub fn write(&self, doc: &mut Document, page: ObjectId, bytes: &[u8]) -> Result<()> {
        let mut refs = Vec::new();
        let mut used = vec![false; self.0.len()];
        let mut from = 0;
        loop {
            let cut = bytes[from..].windows(CUT.len()).position(|w| w == CUT);
            let part = &bytes[from..cut.map_or(bytes.len(), |c| from + c)];
            if let Some(k) = (0..self.0.len()).find(|k| !used[*k] && self.0[*k].1 == part) {
                used[k] = true;
                refs.push(Object::Reference(self.0[k].0));
            } else if !part.iter().all(u8::is_ascii_whitespace) {
                let mut s = Stream::new(Dictionary::new(), part.to_vec());
                let _ = s.compress();
                refs.push(Object::Reference(doc.add_object(Object::Stream(s))));
            }
            match cut {
                Some(c) => from += c + CUT.len(),
                None => break,
            }
        }
        doc.get_dictionary_mut(page)?.set("Contents", Object::Array(refs));
        Ok(())
    }
}

/// `text` dans un flux à part, après le contenu `s` (encadré par `q` … `Q` si `open` niveaux sont à
/// refermer pour retrouver l'état de départ).
pub(crate) fn appended(s: &[u8], open: Option<usize>, text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + text.len() + 64);
    if open.is_some() {
        out.extend_from_slice(b"q");
        out.extend_from_slice(CUT);
    }
    out.extend_from_slice(s);
    out.extend_from_slice(CUT);
    for _ in 0..open.map_or(0, |n| n + 1) {
        out.extend_from_slice(b"Q ");
    }
    out.extend_from_slice(text.as_bytes());
    out.push(b'\n');
    out
}

/// `text` dans un flux à part, avant le contenu `s`.
pub(crate) fn prepended(s: &[u8], text: &str) -> Vec<u8> {
    [text.as_bytes(), CUT, s].concat()
}

/// Transforme tout le contenu d'une page par `m`, sauf ce que PDFReader y a posé dans des flux à part,
/// reconnaissables à `ours`, avant ou après lui.
pub(crate) fn turn(doc: &mut Document, page: ObjectId, m: &Matrix, ours: &str) -> Result<()> {
    let parts = Parts::read(doc, page)?;
    let apart = |b: &[u8]| b.windows(ours.len()).any(|w| w == ours.as_bytes());
    let (Some(from), Some(to)) = (parts.0.iter().position(|(_, b)| !apart(b)), parts.0.iter().rposition(|(_, b)| !apart(b))) else { return Ok(()) };
    let join = |p: &[(ObjectId, Vec<u8>)]| p.iter().map(|(_, b)| b.as_slice()).collect::<Vec<_>>().join(CUT);
    let mut body = join(&parts.0[from..=to]);
    // Efface les « Q » en trop, qui annuleraient la transformation.
    let open = content::scan(&mut body).open;
    let mut out = join(&parts.0[..from]);
    out.extend_from_slice(CUT);
    out.extend_from_slice(format!("q {}\n", cm(m)).as_bytes());
    out.extend_from_slice(CUT);
    out.extend_from_slice(&body);
    out.extend_from_slice(CUT);
    out.extend_from_slice("Q ".repeat(open + 1).as_bytes());
    out.extend_from_slice(CUT);
    out.extend_from_slice(&join(&parts.0[to + 1..]));
    parts.write(doc, page, &out)
}

/// Polices intégrées identiques (ajoutées à chaque relecture du document) : gardées une seule fois.
pub(crate) fn share_fonts(doc: &mut Document) {
    let files: Vec<ObjectId> = doc.objects.values().filter_map(|o| o.as_dict().ok()?.get(b"FontFile2").ok()?.as_reference().ok()).collect();
    let mut first: HashMap<&[u8], ObjectId> = HashMap::new();
    let mut same: HashMap<ObjectId, ObjectId> = HashMap::new();
    for id in files {
        if let Ok(Object::Stream(s)) = doc.get_object(id) {
            let keep = *first.entry(&s.content).or_insert(id);
            if keep != id {
                same.insert(id, keep);
            }
        }
    }
    if same.is_empty() {
        return;
    }
    for o in doc.objects.values_mut() {
        if let Object::Dictionary(d) = o
            && let Some(k) = d.get(b"FontFile2").ok().and_then(|r| r.as_reference().ok()).and_then(|r| same.get(&r)).copied()
        {
            d.set("FontFile2", Object::Reference(k));
        }
    }
}

/* ---------------------------------------------------------------- étiquettes (PDFium) */

/// Étiquette posée sur un objet : sa lettre (O : dessin ; les autres : sondes) et son numéro.
fn tag(b: &dyn PdfiumLibraryBindings, obj: FPDF_PAGEOBJECT) -> Option<(char, usize)> {
    for i in (0..unsafe { b.FPDFPageObj_CountMarks(obj) }.max(0)).rev() {
        let m = unsafe { b.FPDFPageObj_GetMark(obj, i as _) };
        if m.is_null() {
            continue;
        }
        let mut len = 0;
        unsafe { b.FPDFPageObjMark_GetName(m, std::ptr::null_mut(), 0, &mut len) };
        let mut buf = vec![0u16; len as usize / 2 + 1];
        unsafe { b.FPDFPageObjMark_GetName(m, buf.as_mut_ptr() as _, (buf.len() * 2) as _, &mut len) };
        let name = String::from_utf16_lossy(&buf);
        if let Some(rest) = name.trim_end_matches('\0').strip_prefix(TAG) {
            let mut it = rest.chars();
            return Some((it.next()?, it.as_str().parse().ok()?));
        }
    }
    None
}

/// Étiquette d'un contenu marqué, prête à être réécrite.
fn tag_name(m: &content::Mark) -> String {
    let name = m.names.first().map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
    let safe = !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'));
    if safe { name } else { "Span".into() }
}

/// Numéro du dessin dont vient cet objet (document rendu par [`Surgeon::tagged`]).
pub fn op_of(b: &dyn PdfiumLibraryBindings, obj: FPDF_PAGEOBJECT) -> Option<usize> {
    tag(b, obj).filter(|(c, _)| *c == 'O').map(|(_, k)| k)
}

/// Chaîne écrite par PDFium pour le dessin `k` (opérateur compris), dans une page qu'il a réécrite.
pub(crate) fn string_of(pdf: &[u8], page: i32, k: usize) -> Option<Vec<u8>> {
    let doc = Document::load_mem(pdf).ok()?;
    let id = doc.get_pages().into_values().nth(usize::try_from(page).ok()?)?;
    let mut s = Parts::read(&doc, id).ok()?.joined();
    let mark = format!("/{TAG}O{k} ").into_bytes();
    let at = s.windows(mark.len()).position(|w| w == mark)?;
    let scan = content::scan(&mut s);
    let op = scan.ops.iter().find(|o| o.start > at).filter(|o| matches!(o.kind, Kind::Text(b'j' | b'J')))?;
    let text = s[op.start..op.end].to_vec();
    // Seule une chaîne hexadécimale est sûre à recopier dans la copie de mesure.
    text.iter().all(|c| c.is_ascii() && *c != b'(').then_some(text)
}

/// Position de chaque sonde de la page, groupes compris.
fn probes(b: &dyn PdfiumLibraryBindings, page: FPDF_PAGE) -> HashMap<(char, usize), (f64, f64)> {
    let mut todo: Vec<FPDF_PAGEOBJECT> = (0..unsafe { b.FPDFPage_CountObjects(page) }).map(|i| unsafe { b.FPDFPage_GetObject(page, i) }).collect();
    let mut out = HashMap::new();
    while let Some(o) = todo.pop() {
        if o.is_null() {
            continue;
        }
        match unsafe { b.FPDFPageObj_GetType(o) } {
            FORM_OBJECT => todo.extend((0..unsafe { b.FPDFFormObj_CountObjects(o) }.max(0)).map(|i| unsafe { b.FPDFFormObj_GetObject(o, i as _) })),
            TEXT_OBJECT => {
                if let Some(t) = tag(b, o).filter(|(c, _)| *c != 'O') {
                    let mut m = FS_MATRIX { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
                    unsafe { b.FPDFPageObj_GetMatrix(o, &mut m) };
                    out.insert(t, (m.e as f64, m.f as f64));
                }
            }
            _ => {}
        }
    }
    out
}

/* ---------------------------------------------------------------- retouche */

enum Home {
    /// Rang dans la liste des pages retouchées, flux d'origine.
    Page(Parts),
    /// Copie d'un groupe, propre à l'endroit qui le dessine.
    Form,
}

/// Flux retouché : le contenu d'une page, ou celui d'un groupe.
struct Unit {
    id: ObjectId,
    page: i32,
    home: Home,
    res: Dictionary,
    bytes: Vec<u8>,
    scan: Scan,
    /// Numéro de son premier dessin.
    first: usize,
}

struct Edit {
    unit: usize,
    from: usize,
    to: usize,
    with: Vec<u8>,
}

/// Repère d'un opérateur de texte, dans l'espace du flux (points).
pub(crate) struct Gauge {
    /// Origine de la ligne en cours, d'où compte `Td`.
    pub origin: (f64, f64),
    /// Déplacements produits par « 1 0 Td » et « 0 1 Td ».
    pub x: (f64, f64),
    pub y: (f64, f64),
    /// Plume avant et après le texte montré.
    pub before: (f64, f64),
    pub after: (f64, f64),
    /// Avance d'un millier de millièmes de la taille.
    pub em: (f64, f64),
}

/// Repère de chaque texte mesuré, et avance de chaque essai.
pub(crate) type Gauges = (HashMap<usize, Gauge>, Vec<(f64, f64)>);

/// Ce que fait un opérateur avant d'écrire : passer à la ligne (' et "), régler les espaces (").
pub(crate) fn lead(op: &Op) -> String {
    match &op.kind {
        Kind::Text(b'\'') => "T* ".to_string(),
        Kind::Text(b'"') => format!("{} Tw {} Tc T* ", num(op.args.first().copied().unwrap_or(0.0)), num(op.args.get(1).copied().unwrap_or(0.0))),
        _ => String::new(),
    }
}

fn sub(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 - b.0, a.1 - b.1)
}

pub struct Surgeon {
    doc: Document,
    units: Vec<Unit>,
    edits: Vec<Edit>,
    /// Dessin numéroté → (flux, rang dans le flux).
    ops: Vec<(usize, usize)>,
    /// Groupes déjà copiés.
    opened: Vec<usize>,
    /// Dessins retirés ou remplacés : leur description (texte de remplacement) part avec eux.
    touched: Vec<usize>,
    /// La copie temporaire donne les lettres dessinées, pas leur texte de remplacement (PDFium donne à
    /// ces dernières le cadre du bloc entier).
    pub drawn_text: bool,
    probe: ObjectId,
    /// Protection du document d'origine, remise à la fin.
    seal: Option<EncryptionState>,
}

impl Surgeon {
    /// `plain` : PDF en clair ; `pages` : index des pages à retoucher.
    pub fn open(plain: &[u8], pages: &[i32]) -> Result<Surgeon> {
        let doc = Document::load_mem(plain).context("lecture du document")?;
        if doc.is_encrypted() {
            bail!("encrypted");
        }
        Surgeon::of(doc, pages)
    }

    /// Comme [`Surgeon::open`], pour un document protégé : il est déchiffré en mémoire seulement, et
    /// [`Surgeon::finish`] lui remet la même protection (mêmes mots de passe, mêmes droits).
    pub fn unseal(bytes: &[u8], password: &str, pages: &[i32]) -> Result<Surgeon> {
        let mut doc = Document::load_mem_with_options(bytes, LoadOptions::with_password(password)).context("lecture du document")?;
        let seal = doc.encryption_state.take().context("encrypted")?;
        let mut s = Surgeon::of(doc, pages)?;
        s.seal = Some(seal);
        Ok(s)
    }

    fn of(mut doc: Document, pages: &[i32]) -> Result<Surgeon> {
        let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let mut font = Dictionary::new();
        for (k, v) in [("Type", "Font"), ("Subtype", "Type1"), ("BaseFont", "Helvetica")] {
            font.set(k, Object::Name(v.into()));
        }
        let probe = doc.add_object(Object::Dictionary(font));
        let mut s = Surgeon { doc, units: Vec::new(), edits: Vec::new(), ops: Vec::new(), opened: Vec::new(), touched: Vec::new(), drawn_text: false, probe, seal: None };
        for p in pages {
            let id = *usize::try_from(*p).ok().and_then(|p| ids.get(p)).context("bad_page")?;
            let parts = Parts::read(&s.doc, id)?;
            let res = resources(&s.doc, id);
            let bytes = parts.joined();
            s.add_unit(id, *p, Home::Page(parts), res, bytes, content::IDENTITY);
        }
        Ok(s)
    }

    fn add_unit(&mut self, id: ObjectId, page: i32, home: Home, res: Dictionary, bytes: Vec<u8>, ctm: Matrix) {
        // Les « Q » en trop ne sont effacés que dans la copie parcourue : la page garde ses octets.
        let scan = scan_from(&mut bytes.clone(), ctm);
        let first = self.ops.len();
        self.ops.extend((0..scan.ops.len()).map(|i| (self.units.len(), i)));
        self.units.push(Unit { id, page, home, res, bytes, scan, first });
    }

    pub fn op(&self, k: usize) -> Result<&Op> {
        let (u, i) = *self.ops.get(k).context("dessin inconnu")?;
        Ok(&self.units[u].scan.ops[i])
    }

    /// Contenu de `u` avec ses retouches, plus les insertions `extra` (dans l'ordre du flux).
    fn assemble(&self, u: usize, extra: &[Edit]) -> Vec<u8> {
        let s = &self.units[u].bytes;
        let mut all: Vec<&Edit> = extra.iter().chain(self.edits.iter().filter(|e| e.unit == u)).collect();
        // Tri stable : à la même place, une insertion passe avant un remplacement.
        all.sort_by_key(|e| (e.from, e.to));
        let mut out = Vec::with_capacity(s.len() + all.iter().map(|e| e.with.len()).sum::<usize>());
        let mut at = 0;
        for e in all {
            out.extend_from_slice(&s[at.min(e.from)..e.from]);
            out.extend_from_slice(&e.with);
            at = at.max(e.to);
        }
        out.extend_from_slice(&s[at..]);
        out
    }

    fn save(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.doc.save_to(&mut out).context("écriture du document")?;
        Ok(out)
    }

    /// Copie temporaire où chaque dessin est numéroté ; `around` : octets ajoutés avant et après un
    /// dessin.
    fn marked(&mut self, around: impl Fn(usize, &Op) -> Option<(String, String)>) -> Result<Vec<u8>> {
        for u in 0..self.units.len() {
            let mut extra = Vec::new();
            for (i, op) in self.units[u].scan.ops.iter().enumerate() {
                let k = self.units[u].first + i;
                let (before, after) = around(k, op).unwrap_or_default();
                extra.push(Edit { unit: u, from: op.start, to: op.start, with: format!(" {before} /{TAG}O{k} BMC ").into_bytes() });
                extra.push(Edit { unit: u, from: op.end, to: op.end, with: format!(" EMC {after} ").into_bytes() });
            }
            if self.drawn_text {
                for m in self.units[u].scan.marks.iter().filter(|m| !m.names.first().is_some_and(|n| n == b"OC")) {
                    extra.push(Edit { unit: u, from: m.start, to: m.end, with: format!("/{} BMC", tag_name(m)).into_bytes() });
                }
            }
            let bytes = self.assemble(u, &extra);
            let mut res = self.units[u].res.clone();
            let mut fonts = dict_at(&self.doc, res.get(b"Font").ok()).unwrap_or_default();
            fonts.set(PROBE, Object::Reference(self.probe));
            res.set("Font", Object::Dictionary(fonts));
            let id = self.units[u].id;
            if matches!(self.units[u].home, Home::Page(_)) {
                let c = self.doc.add_object(Object::Stream(Stream::new(Dictionary::new(), bytes)));
                let d = self.doc.get_dictionary_mut(id)?;
                d.set("Contents", Object::Reference(c));
                d.set("Resources", Object::Dictionary(res));
            } else {
                self.set_form(id, bytes, res)?;
            }
        }
        let out = self.save();
        // Les flux temporaires ne s'accumulent pas.
        for u in &self.units {
            if matches!(u.home, Home::Page(_))
                && let Ok(c) = self.doc.get_dictionary(u.id)?.get(b"Contents").and_then(|c| c.as_reference())
            {
                self.doc.objects.remove(&c);
            }
        }
        out
    }

    fn set_form(&mut self, id: ObjectId, bytes: Vec<u8>, res: Dictionary) -> Result<()> {
        let s = self.doc.get_object_mut(id)?.as_stream_mut()?;
        s.dict.set("Resources", Object::Dictionary(res));
        s.set_plain_content(bytes);
        Ok(())
    }

    /// Copie temporaire à faire lire par PDFium : voir [`op_of`].
    pub fn tagged(&mut self) -> Result<Vec<u8>> {
        self.marked(|_, _| None)
    }

    pub fn is_open(&self, form: usize) -> bool {
        self.opened.contains(&form)
    }

    /// Prépare la retouche du groupe dessiné par `k` : copie propre à ce dessin, contenu numéroté (à
    /// la prochaine copie temporaire).
    pub fn open_form(&mut self, k: usize) -> Result<()> {
        if self.is_open(k) {
            return Ok(());
        }
        let (u, i) = *self.ops.get(k).context("dessin inconnu")?;
        let op = &self.units[u].scan.ops[i];
        let (from, to, page) = (op.start, op.end, self.units[u].page);
        let Kind::Object(Some(name)) = &op.kind else { bail!("groupe introuvable") };
        let xobjects = dict_at(&self.doc, self.units[u].res.get(b"XObject").ok()).context("groupe introuvable")?;
        let source = xobjects.get(name).and_then(|o| o.as_reference()).context("groupe introuvable")?;
        let form = self.doc.get_object(source)?.as_stream()?;
        let bytes = decoded(form)?;
        let mut dict = form.dict.clone();
        dict.remove(b"Filter");
        dict.remove(b"DecodeParms");
        // Sans ressources à lui, un groupe emploie celles de la page.
        let res = dict_at(&self.doc, dict.get(b"Resources").ok()).unwrap_or_else(|| self.units[u].res.clone());
        let ctm = dict.get(b"Matrix").ok().and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok().cloned()).and_then(|a| {
            let v: Vec<f64> = a.iter().filter_map(|x| x.as_float().ok()).map(f64::from).collect();
            Matrix::try_from(v).ok()
        });
        let id = self.doc.add_object(Object::Stream(Stream::new(dict, bytes.clone()).with_compression(false)));
        let name = self.name(u, "XObject", Object::Reference(id))?;
        self.edits.push(Edit { unit: u, from, to, with: format!("/{name} Do").into_bytes() });
        self.add_unit(id, page, Home::Form, res, bytes, ctm.unwrap_or(content::IDENTITY));
        self.opened.push(k);
        Ok(())
    }

    /// Ajoute une ressource au flux `u` sous un nom libre.
    fn name(&mut self, u: usize, category: &str, value: Object) -> Result<String> {
        let mut d = dict_at(&self.doc, self.units[u].res.get(category.as_bytes()).ok()).unwrap_or_default();
        let name = (0..).map(|n| format!("PRr{n}")).find(|n| !d.has(n.as_bytes())).context("nom de ressource")?;
        d.set(name.as_str(), value);
        self.units[u].res.set(category, Object::Dictionary(d));
        Ok(name)
    }

    /// Retire un tracé, un dégradé ou une image ; une découpe posée par le tracé reste en vigueur.
    pub fn remove(&mut self, k: usize) -> Result<()> {
        let (unit, _) = *self.ops.get(k).context("dessin inconnu")?;
        let op = self.op(k)?;
        let (from, to, with) = match op.kind {
            Kind::Text(_) => bail!("texte à retirer avec remove_text"),
            Kind::Path { from: Some(from), clip: false } => (from, op.end, &b" "[..]),
            Kind::Path { .. } => (op.start, op.end, &b" n "[..]),
            _ => (op.start, op.end, &b" "[..]),
        };
        self.edits.push(Edit { unit, from, to, with: with.to_vec() });
        self.touched.push(k);
        Ok(())
    }

    /// Dessine une image (carré unité placé par `m`, dans le repère des objets du flux) à la place du
    /// dessin `k` ; pour un texte, juste avant son bloc BT … ET, où une image n'est pas permise.
    pub fn draw_instead(&mut self, k: usize, mut image: Stream, mask: Option<Stream>, m: &Matrix) -> Result<()> {
        let (u, _) = *self.ops.get(k).context("dessin inconnu")?;
        let op = self.op(k)?;
        let ((from, ctm), to) = match op.kind {
            Kind::Text(_) => {
                let at = op.block.unwrap_or((op.start, op.ctm));
                (at, at.0)
            }
            _ => ((op.start, op.ctm), op.end),
        };
        let place = cm(&mul(m, &invert(&ctm).context("matrice non inversible")?));
        if let Some(mask) = mask {
            let id = self.doc.add_object(Object::Stream(mask));
            image.dict.set("SMask", Object::Reference(id));
        }
        let id = self.doc.add_object(Object::Stream(image));
        let name = self.name(u, "XObject", Object::Reference(id))?;
        // L'image rendue tient déjà compte de l'opacité du dessin.
        let mut full = Dictionary::new();
        full.set("Type", Object::Name(b"ExtGState".to_vec()));
        full.set("ca", Object::Integer(1));
        let gs = self.name(u, "ExtGState", Object::Dictionary(full))?;
        self.edits.push(Edit { unit: u, from, to, with: format!(" q /{gs} gs {place} /{name} Do Q ").into_bytes() });
        self.touched.push(k);
        Ok(())
    }

    /// Retire des textes ; ce qui les suit sur la même ligne ne bouge pas. `new` : texte écrit à la
    /// place de l'un d'eux (chaîne et opérateur, dans l'encodage de sa police).
    pub fn remove_text(&mut self, pdfium: &Pdfium, gone: &[usize], new: Option<(usize, &[u8])>) -> Result<()> {
        if gone.is_empty() {
            return Ok(());
        }
        let written = |k: usize| new.filter(|(n, _)| *n == k).map(|(_, t)| t);
        // Sondes : position avant (A), après (B), après un recul de −1000 (C), après le nouveau texte (N).
        let copy = self.marked(|k, op| {
            gone.contains(&k).then(|| {
                let probe = |c: char, first: &str| format!("/{TAG}{c}{k} BMC q {first} /{PROBE} 1 Tf 0 Tr (x) Tj Q EMC ");
                let lead = lead(op);
                let mut before = probe('A', &lead);
                if let Some(t) = written(k) {
                    // Chaîne hexadécimale : du texte simple.
                    before += &format!("q {lead} {} /{TAG}N{k} BMC /{PROBE} 1 Tf 0 Tr (x) Tj EMC Q ", String::from_utf8_lossy(t));
                }
                (before, probe('B', "") + &probe('C', "[-1000] TJ"))
            })
        })?;
        let d = pdfium.load_pdf_from_byte_vec(copy, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let b = raw_bindings();
        let mut at = HashMap::new();
        for u in self.units.iter().filter(|u| matches!(u.home, Home::Page(_))) {
            at.extend(probes(b, d.pages().get(u.page)?.raw_handle()));
        }
        drop(d);
        for &k in gone {
            let get = |c: char| at.get(&(c, k)).copied().context("position du texte inconnue");
            let (a, after, unit) = (get('A')?, get('B')?, get('C')?);
            let start = if written(k).is_some() { get('N')? } else { a };
            let (dx, dy) = (after.0 - start.0, after.1 - start.1);
            let (ux, uy) = (unit.0 - after.0, unit.1 - after.1);
            let len = ux * ux + uy * uy;
            // Avance le long de la ligne ; écriture verticale : le long de la colonne.
            let (along, across) = (dx * ux + dy * uy, dy * ux - dx * uy);
            let n = if len < 1e-12 { 0.0 } else { -1000.0 * if across.abs() > along.abs() { across } else { along } / len };
            let op = self.op(k)?;
            let mut with = format!(" {}", lead(op)).into_bytes();
            if let Some(t) = written(k) {
                with.extend_from_slice(t);
            }
            if n.abs() > 1e-3 {
                with.extend_from_slice(format!(" [{}] TJ", num(n)).as_bytes());
            }
            with.push(b' ');
            let (from, to) = (op.start, op.end);
            self.edits.push(Edit { unit: self.ops[k].0, from, to, with });
            self.touched.push(k);
        }
        Ok(())
    }

    /// Mesure le repère de chaque texte de `ops`, et l'avance (vecteur) des essais `trials` : du texte
    /// écrit à la place du dessin donné, dans son état (le dessin doit être dans `ops`).
    pub(crate) fn gauge(&mut self, pdfium: &Pdfium, ops: &[usize], trials: &[(usize, String)]) -> Result<Gauges> {
        let wanted: HashSet<usize> = ops.iter().copied().collect();
        let mut of: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, (k, _)) in trials.iter().enumerate() {
            of.entry(*k).or_default().push(i);
        }
        let copy = self.marked(|k, op| {
            wanted.contains(&k).then(|| {
                let lead = lead(op);
                let end = |c: char, n: usize| format!("/{TAG}{c}{n} BMC /{PROBE} 1 Tf 0 Tr (x) Tj EMC");
                let probe = |c: char, first: &str| format!(" q {lead} {first} {} Q ", end(c, k));
                let mut before = probe('A', "") + &probe('L', "0 0 Td") + &probe('X', "1000 0 Td") + &probe('Y', "0 1000 Td") + &probe('E', "[-1000] TJ");
                for i in of.get(&k).into_iter().flatten() {
                    before += &format!(" q {lead} {} {} Q ", trials[*i].1, end('M', *i));
                }
                (before, format!(" q {} Q ", end('B', k)))
            })
        })?;
        let d = pdfium.load_pdf_from_byte_vec(copy, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let b = raw_bindings();
        let mut at = HashMap::new();
        for u in self.units.iter().filter(|u| matches!(u.home, Home::Page(_))) {
            at.extend(probes(b, d.pages().get(u.page)?.raw_handle()));
        }
        let get = |c: char, k: usize| at.get(&(c, k)).copied().context("position du texte inconnue");
        let mut out = HashMap::new();
        for &k in ops {
            let (before, origin) = (get('A', k)?, get('L', k)?);
            let per = |c: char| get(c, k).map(|p| sub(p, origin)).map(|v| (v.0 / 1000.0, v.1 / 1000.0));
            out.insert(k, Gauge { origin, x: per('X')?, y: per('Y')?, before, after: get('B', k)?, em: sub(get('E', k)?, before) });
        }
        let widths = trials.iter().enumerate().map(|(i, (k, _))| Ok(sub(get('M', i)?, out.get(k).context("essai sans repère")?.before))).collect::<Result<_>>()?;
        Ok((out, widths))
    }

    /// Octets d'un dessin de page, opérandes comprises.
    pub(crate) fn source(&self, k: usize) -> Result<&[u8]> {
        let op = self.op(k)?;
        Ok(&self.units[self.ops[k].0].bytes[op.start..op.end])
    }

    /// Ressource du flux de la première page ouverte.
    pub(crate) fn resource(&self, category: &str, name: &[u8]) -> Option<Dictionary> {
        dict_at(&self.doc, dict_at(&self.doc, self.units[0].res.get(category.as_bytes()).ok())?.get(name).ok())
    }

    /// Ajoute une police à la première page ouverte ; renvoie son nom de ressource. `build` range ses
    /// objets dans le document.
    pub(crate) fn add_font(&mut self, build: impl FnOnce(&mut Document) -> Dictionary) -> Result<String> {
        let d = build(&mut self.doc);
        let id = self.doc.add_object(Object::Dictionary(d));
        self.name(0, "Font", Object::Reference(id))
    }

    /// Document et première page ouverte.
    pub(crate) fn page(&self) -> (&Document, ObjectId) {
        (&self.doc, self.units[0].id)
    }

    pub(crate) fn page_mut(&mut self) -> (&mut Document, ObjectId) {
        (&mut self.doc, self.units[0].id)
    }

    /// Contenu d'origine de la première page ouverte.
    pub(crate) fn page_scan(&self) -> (&Scan, &[u8]) {
        (&self.units[0].scan, &self.units[0].bytes)
    }

    /// Remplace des octets [de, à) de la première page ouverte, sans toucher à ce qui la décrit.
    pub(crate) fn graft(&mut self, edits: Vec<(usize, usize, Vec<u8>)>) {
        self.edits.extend(edits.into_iter().map(|(from, to, with)| Edit { unit: 0, from, to, with }));
    }

    /// Dessine le tracé `ops[0]` une fois par matrice (dans le repère du contenu), et retire les autres.
    pub(crate) fn repaint(&mut self, ops: &[usize], places: &[Matrix]) -> Result<()> {
        let mut edits = Vec::new();
        for (i, k) in ops.iter().enumerate() {
            let op = self.op(*k)?;
            let Kind::Path { from: Some(from), clip: false } = op.kind else { return Ok(()) };
            let mut with = b" ".to_vec();
            if i == 0 {
                let back = invert(&op.ctm).context("matrice non inversible")?;
                for m in places {
                    with.extend_from_slice(format!("q {} ", cm(&mul(&mul(&op.ctm, m), &back))).as_bytes());
                    with.extend_from_slice(&self.units[0].bytes[from..op.end]);
                    with.extend_from_slice(b" Q ");
                }
            }
            edits.push((from, op.end, with));
        }
        self.graft(edits);
        Ok(())
    }

    /// Remplace les octets d'un dessin sans que son texte change : sa description reste vraie.
    pub(crate) fn replace_plain(&mut self, k: usize, with: Vec<u8>) -> Result<()> {
        let op = self.op(k)?;
        let edit = (op.start, op.end, with);
        self.graft(vec![edit]);
        Ok(())
    }

    /// Remplace les octets d'un dessin.
    pub(crate) fn replace(&mut self, k: usize, with: Vec<u8>) -> Result<()> {
        let op = self.op(k)?;
        let (from, to) = (op.start, op.end);
        self.edits.push(Edit { unit: self.ops[k].0, from, to, with });
        self.touched.push(k);
        Ok(())
    }

    /// Retire ce que dessinent les contenus marqués « /OC /Nom », pour les noms donnés page par page (dans
    /// l'ordre de [`Surgeon::open`]). Renvoie les images et groupes qui ne sont plus dessinés là.
    pub(crate) fn hide(&mut self, pdfium: &Pdfium, names: &[HashSet<Vec<u8>>]) -> Result<Vec<ObjectId>> {
        let (mut texts, mut others) = (Vec::new(), Vec::new());
        let mut undrawn = Vec::new();
        let mut plain = Vec::new();
        for (u, names) in names.iter().enumerate() {
            let unit = &mut self.units[u];
            let marks = &unit.scan.marks;
            let off: HashSet<usize> = (0..marks.len()).filter(|m| marks[*m].names.first().is_some_and(|n| n == b"OC") && marks[*m].names.get(1).is_some_and(|n| names.contains(n))).collect();
            let gone = |op: &Op| op.marks.iter().any(|m| off.contains(m));
            for (i, op) in unit.scan.ops.iter().enumerate().filter(|(_, op)| gone(op)) {
                if matches!(op.kind, Kind::Text(_)) { texts.push(unit.first + i) } else { others.push(unit.first + i) }
            }
            // Le calque n'existera plus ; à l'intérieur, une description sans dessin partirait seule.
            let described: HashSet<usize> = unit.scan.ops.iter().filter(|op| gone(op)).flat_map(|op| op.marks.iter().copied()).collect();
            for (m, mark) in marks.iter().enumerate() {
                let inside = off.iter().any(|o| mark.start >= marks[*o].end && marks[*o].close.is_none_or(|c| mark.start < c));
                if off.contains(&m) || (inside && !described.contains(&m)) {
                    plain.push(Edit { unit: u, from: mark.start, to: mark.end, with: b"/Span BMC".to_vec() });
                }
            }
            // Noms qui ne servaient qu'à ces dessins.
            let name_of = |op: &Op| if let Kind::Object(Some(n)) = &op.kind { Some(n.clone()) } else { None };
            let kept: HashSet<Vec<u8>> = unit.scan.ops.iter().filter(|op| !gone(op)).filter_map(name_of).collect();
            let dropped: HashSet<Vec<u8>> = unit.scan.ops.iter().filter(|op| gone(op)).filter_map(name_of).filter(|n| !kept.contains(n)).collect();
            if !dropped.is_empty()
                && let Some(mut d) = dict_at(&self.doc, unit.res.get(b"XObject").ok())
            {
                undrawn.extend(dropped.iter().filter_map(|n| d.remove(n)?.as_reference().ok()));
                unit.res.set("XObject", Object::Dictionary(d));
            }
        }
        self.remove_text(pdfium, &texts, None)?;
        for k in others {
            self.remove(k)?;
        }
        self.edits.extend(plain);
        Ok(undrawn)
    }

    /// Document retouché. Ce que plus rien n'emploie (ancien contenu) n'y est plus.
    pub fn finish(mut self) -> Result<Vec<u8>> {
        self.write_all()?;
        share_fonts(&mut self.doc);
        self.doc.prune_objects();
        if let Some(seal) = self.seal.take() {
            self.doc.encrypt(&seal).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        self.save()
    }

    /// Document retouché, sans clore la retouche : [`Surgeon::reset_text`] peut encore y renoncer.
    pub fn written(&mut self) -> Result<Vec<u8>> {
        let doc = self.doc.clone();
        self.write_all()?;
        share_fonts(&mut self.doc);
        self.doc.prune_objects();
        let out = self.save();
        self.doc = doc;
        out
    }

    /// Retire le texte de remplacement (ActualText, Alt, E) des dessins touchés, dans l'arbre de
    /// structure et dans le contenu : il répéterait un texte qui n'est plus là. Renvoie, pour chaque
    /// flux, les contenus marqués à réécrire.
    fn undescribed(&mut self) -> Vec<Vec<Edit>> {
        let mut out: Vec<Vec<Edit>> = self.units.iter().map(|_| Vec::new()).collect();
        let mut content: HashSet<(ObjectId, i64)> = HashSet::new();
        let mut seen = HashSet::new();
        let ids: Vec<ObjectId> = self.doc.get_pages().into_values().collect();
        for (u, i) in self.touched.iter().map(|k| self.ops[*k]) {
            let unit = &self.units[u];
            for m in &unit.scan.ops[i].marks {
                let mark = &unit.scan.marks[*m];
                let tag = tag_name(mark);
                // Un calque (OC) règle l'affichage : gardé tel quel.
                if tag == "OC" || !seen.insert((u, *m)) {
                    continue;
                }
                let raw = &unit.bytes[mark.start..mark.end];
                let id = match mark.names.get(1).filter(|_| !raw.contains(&b'<')) {
                    Some(n) => dict_at(&self.doc, unit.res.get(b"Properties").ok()).and_then(|p| dict_at(&self.doc, p.get(n).ok())).and_then(|d| d.get(b"MCID").ok()?.as_i64().ok()),
                    None => raw.windows(5).position(|w| w == b"/MCID").and_then(|at| String::from_utf8_lossy(&raw[at + 5..]).trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()),
                };
                if let (Some(id), Some(page)) = (id, usize::try_from(unit.page).ok().and_then(|p| ids.get(p))) {
                    content.insert((*page, id));
                }
                let with = id.map_or(format!("/{tag} BMC"), |id| format!("/{tag} <</MCID {id}>> BDC"));
                out[u].push(Edit { unit: u, from: mark.start, to: mark.end, with: with.into_bytes() });
            }
        }
        if content.is_empty() {
            return out;
        }
        // Éléments de structure qui décrivent ce contenu, puis leurs parents.
        let page_of = |d: &Dictionary| d.get(b"Pg").and_then(|p| p.as_reference()).ok();
        let mut todo: Vec<ObjectId> = Vec::new();
        for (id, o) in &self.doc.objects {
            let Ok(d) = o.as_dict() else { continue };
            let Ok(kids) = d.get(b"K") else { continue };
            let kids = self.doc.dereference(kids).map_or(kids, |(_, o)| o);
            let single = std::slice::from_ref(kids);
            let hit = kids.as_array().map_or(single, |a| a.as_slice()).iter().any(|k| {
                let k = self.doc.dereference(k).map_or(k, |(_, o)| o);
                let (page, n) = match k {
                    Object::Integer(n) => (page_of(d), Some(*n)),
                    Object::Dictionary(r) => (page_of(r).or_else(|| page_of(d)), r.get(b"MCID").ok().and_then(|n| n.as_i64().ok())),
                    _ => (None, None),
                };
                // Page non précisée : dans le doute, l'élément est compris.
                n.is_some_and(|n| content.iter().any(|(p, m)| *m == n && page.is_none_or(|q| q == *p)))
            });
            if hit {
                todo.push(*id);
            }
        }
        let mut done = HashSet::new();
        while let Some(id) = todo.pop() {
            if done.insert(id)
                && let Ok(d) = self.doc.get_dictionary_mut(id)
            {
                for key in [&b"ActualText"[..], b"Alt", b"E", b"T"] {
                    d.remove(key);
                }
                todo.extend(d.get(b"P").and_then(|p| p.as_reference()));
            }
        }
        out
    }

    fn write_all(&mut self) -> Result<()> {
        let plainer = self.undescribed();
        for (u, extra) in plainer.into_iter().enumerate() {
            let bytes = self.assemble(u, &extra);
            let id = self.units[u].id;
            let res = self.units[u].res.clone();
            match &self.units[u].home {
                Home::Page(parts) => {
                    parts.write(&mut self.doc, id, &bytes)?;
                    self.doc.get_dictionary_mut(id)?.set("Resources", Object::Dictionary(res));
                }
                Home::Form => {
                    self.set_form(id, bytes, res)?;
                    if let Ok(s) = self.doc.get_object_mut(id).and_then(|o| o.as_stream_mut()) {
                        s.allows_compression = true;
                        let _ = s.compress();
                    }
                }
            }
        }
        Ok(())
    }

    /// Oublie les retouches préparées (les groupes ouverts le restent).
    pub fn reset_text(&mut self) {
        let forms: Vec<(usize, usize)> = self.opened.iter().map(|k| self.ops[*k]).map(|(u, i)| (u, self.units[u].scan.ops[i].start)).collect();
        self.touched.clear();
        self.edits.retain(|e| forms.contains(&(e.unit, e.from)));
    }
}
