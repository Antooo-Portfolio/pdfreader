//! Phase 2, « Valider une signature numérique » : que valent les signatures d'un PDF ?
//!
//! Deux questions distinctes pour chacune :
//! - les octets signés sont-ils intacts, et par qui ont-ils été signés ([`crate::certcheck`]) ;
//! - ce qui a été ajouté au fichier ensuite change-t-il ce que le signataire avait sous les yeux ?
//!   Pour le savoir, la version signée (le début du fichier) est comparée au document actuel, objet
//!   par objet. Dans le doute, la signature n'est pas dite valide.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Result, bail};
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId};
use serde::Serialize;

use crate::certcheck::{self, Checked, Format, Seal, Signatory, Stamp};
use crate::certs::from_civil;
use crate::formedit::{annots, field_of, full_name, inherited, is_widget, number, text};
use crate::surgery::dict_at;

/// Nature d'un changement fait après la signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// Autre signature, ou emplacement prévu pour elle.
    Signed,
    /// Preuves de validité ou horodatage ajoutés pour l'archivage.
    Archive,
    /// Champs remplis.
    Filled,
    /// Commentaires ajoutés, modifiés ou supprimés.
    Comments,
    /// Signets ou numéros de page.
    Bookmarks,
    /// Champs ajoutés, déplacés, réglés autrement ou supprimés.
    Fields,
    /// Pages ajoutées, supprimées ou déplacées.
    Pages,
    /// Contenu d'une page.
    Content,
    /// Une signature déjà faite a été modifiée ou redessinée.
    Signature,
    /// Autres éléments : calques, scripts, pièces jointes…
    Document,
    /// Impossible à déterminer.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Signature exacte, et rien d'interdit depuis.
    Valid,
    /// Signature exacte, mais le document a été changé après elle.
    Changed,
    /// Les octets signés ont été modifiés, ou la signature est fausse.
    Broken,
    /// La signature est abîmée ou ne couvre pas ce qu'elle devrait.
    Damaged,
    /// Format que Windows ne sait pas contrôler.
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Approval,
    /// Signature de l'auteur, qui fixe les modifications permises.
    Certification,
    Timestamp,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// Nom du champ.
    pub field: String,
    /// Page (à partir de 0) où elle est placée.
    pub page: Option<usize>,
    pub purpose: Purpose,
    /// Certification : ce que l'auteur permet. 1 : rien ; 2 : remplir et signer ; 3 : commenter aussi.
    pub allowed: Option<i64>,
    pub verdict: Verdict,
    /// Nom inscrit par le logiciel du signataire : utile seulement sans certificat lisible.
    pub name: String,
    pub reason: String,
    pub location: String,
    /// Date annoncée (horloge du signataire), en millisecondes.
    pub date: Option<i64>,
    pub signer: Option<Signatory>,
    pub stamp: Option<Stamp>,
    pub hash: String,
    /// Changements faits depuis.
    pub changes: Vec<Change>,
    /// Ceux qui font que la signature ne vaut plus pour le document actuel.
    pub breaking: Vec<Change>,
    /// Champs remplis depuis, et pages au contenu changé (à partir de 0).
    pub filled: Vec<String>,
    pub pages: Vec<usize>,
    /// Taille de la version signée ; `current` : c'est le fichier actuel.
    pub end: usize,
    pub current: bool,
}

/* ------------------------------------------------------------------ lecture */

/// Champ de signature et son dictionnaire /V, s'il est signé.
struct Field {
    id: ObjectId,
    name: String,
    page: Option<usize>,
    value: Option<Dictionary>,
}

/// Champs du document : ceux du formulaire, puis les widgets qu'il ne cite pas.
fn all_fields(doc: &Document) -> Vec<ObjectId> {
    let form = doc.catalog().ok().and_then(|c| dict_at(doc, c.get(b"AcroForm").ok()));
    let mut todo: Vec<ObjectId> = form.iter().filter_map(|f| f.get(b"Fields").ok()).filter_map(|a| doc.dereference(a).ok()).filter_map(|(_, a)| a.as_array().ok()).flatten().filter_map(|o| o.as_reference().ok()).collect();
    for page in doc.page_iter() {
        todo.extend(annots(doc, page).0.iter().filter_map(|a| a.as_reference().ok()).filter(|a| doc.get_dictionary(*a).is_ok_and(is_widget)).map(|a| field_of(doc, a)));
    }
    todo.reverse();
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Ok(d) = doc.get_dictionary(id) else { continue };
        let kids: Vec<ObjectId> = d.get(b"Kids").ok().and_then(|k| doc.dereference(k).ok()).and_then(|(_, k)| k.as_array().ok()).into_iter().flatten().filter_map(|k| k.as_reference().ok()).collect();
        if d.has(b"T") || kids.is_empty() {
            out.push(id);
        }
        // Les enfants sans nom sont les emplacements du même champ.
        todo.extend(kids.into_iter().rev().filter(|k| doc.get_dictionary(*k).is_ok_and(|d| d.has(b"T"))));
    }
    out
}

fn signature_fields(doc: &Document) -> Vec<Field> {
    let mut place: HashMap<ObjectId, usize> = HashMap::new();
    for (i, page) in doc.page_iter().enumerate() {
        for a in annots(doc, page).0.iter().filter_map(|a| a.as_reference().ok()) {
            place.entry(a).or_insert(i);
            place.entry(field_of(doc, a)).or_insert(i);
        }
    }
    all_fields(doc)
        .into_iter()
        .filter(|id| inherited(doc, *id, b"FT").is_some_and(|t| t.as_name().is_ok_and(|t| t == b"Sig")))
        .map(|id| Field { id, name: full_name(doc, id), page: place.get(&id).copied(), value: inherited(doc, id, b"V").and_then(|v| v.as_dict().ok().cloned()).filter(|v| v.has(b"Contents") || v.has(b"ByteRange")) })
        .collect()
}

/// Le document porte-t-il déjà une signature ?
pub(crate) fn is_signed(doc: &Document) -> bool {
    signature_fields(doc).iter().any(|f| f.value.is_some())
}

/// `after` fait-il perdre à `before` la certification de son auteur ? Non si elle ne valait déjà plus,
/// ou si l'un des deux ne se lit pas : ce n'est qu'un avertissement avant d'enregistrer.
pub fn breaks_certification(before: &[u8], after: &[u8], password: Option<&str>) -> bool {
    let valid = |bytes: &[u8]| {
        let pages = load(bytes, password).ok()?.page_iter().count();
        let list = check(bytes, password, pages).ok()?;
        list.iter().find(|r| r.purpose == Purpose::Certification).map(|r| r.verdict == Verdict::Valid)
    };
    valid(before) == Some(true) && valid(after) == Some(false)
}

fn name_of<'a>(d: &'a Dictionary, key: &[u8]) -> &'a [u8] {
    d.get(key).and_then(|n| n.as_name()).unwrap_or_default()
}

/// Date PDF « D:AAAAMMJJhhmmss+01'00' », en millisecondes.
pub fn pdf_date(s: &str) -> Option<i64> {
    let s = s.strip_prefix("D:").unwrap_or(s);
    if !s.is_ascii() {
        return None;
    }
    let n = |a: usize, b: usize, missing: i64| s.get(a..b).filter(|t| t.bytes().all(|c| c.is_ascii_digit())).map_or(Some(missing), |t| t.parse().ok());
    s.get(..4).filter(|y| y.bytes().all(|c| c.is_ascii_digit()))?;
    let at = from_civil([n(0, 4, 0)?, n(4, 6, 1)?, n(6, 8, 1)?, n(8, 10, 0)?, n(10, 12, 0)?, n(12, 14, 0)?])?;
    let zone = s.get(14..).unwrap_or_default();
    let sign = match zone.bytes().next() {
        Some(b'+') => 1,
        Some(b'-') => -1,
        _ => return Some(at),
    };
    // « +01'00' », mais aussi « +0100 » chez certains logiciels.
    let digits: String = zone.chars().filter(char::is_ascii_digit).collect();
    let two = |a: usize| digits.get(a..a + 2).and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
    Some(at - sign * (two(0) * 60 + two(2)) * 60_000)
}

/// Octets de la signature et étendue couverte : tout, du début à `end`, sauf la signature elle-même.
fn covered(bytes: &[u8], sig: &Dictionary, doc: &Document) -> Option<(Vec<u8>, [usize; 3])> {
    let (_, range) = doc.dereference(sig.get(b"ByteRange").ok()?).ok()?;
    let r: Vec<usize> = range.as_array().ok()?.iter().map(|n| n.as_i64().ok().and_then(|n| usize::try_from(n).ok())).collect::<Option<_>>()?;
    let [0, a, b, len] = r[..] else { return None };
    let end = b.checked_add(len)?;
    if a >= b || end > bytes.len() || bytes[a] != b'<' || bytes[b - 1] != b'>' {
        return None;
    }
    // Rien d'autre ne doit se cacher dans la partie non couverte.
    let hex: Vec<u8> = bytes[a + 1..b - 1].iter().copied().filter(|c| !c.is_ascii_whitespace()).collect();
    if hex.is_empty() || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    let cms: Vec<u8> = hex.chunks(2).map(|c| digit(c[0]) << 4 | c.get(1).map_or(0, |c| digit(*c))).collect();
    // … et c'est bien la signature de ce champ (un document chiffré ne permet pas de le relire).
    if !doc.was_encrypted() && sig.get(b"Contents").and_then(|c| c.as_str()).ok()? != cms {
        return None;
    }
    Some((cms, [a, b, end]))
}

fn load(bytes: &[u8], password: Option<&str>) -> Result<Document> {
    let doc = match password {
        Some(p) if !p.is_empty() => Document::load_mem_with_options(bytes, LoadOptions::with_password(p)),
        _ => Document::load_mem(bytes),
    };
    doc.map_err(|e| anyhow::anyhow!("unreadable: {e}"))
}

/// Contrôle toutes les signatures, de la plus ancienne à la plus récente. `pages` : nombre de pages
/// affichées ; s'il ne correspond pas à ce qui est lu ici, le fichier est ambigu et rien n'est dit valide.
pub fn check(bytes: &[u8], password: Option<&str>, pages: usize) -> Result<Vec<Report>> {
    let doc = load(bytes, password)?;
    let ambiguous = doc.page_iter().count() != pages;
    let signed: Vec<Field> = signature_fields(&doc).into_iter().filter(|f| f.value.is_some()).collect();
    if signed.len() > 200 {
        bail!("too_many");
    }
    let certified = doc.catalog().ok().and_then(|c| dict_at(&doc, c.get(b"Perms").ok())).and_then(|p| p.get(b"DocMDP").and_then(|d| d.as_reference()).ok());
    let mut out: Vec<Report> = signed.iter().map(|f| one(bytes, password, &doc, f, certified)).collect();
    for r in out.iter_mut().filter(|r| ambiguous && r.verdict == Verdict::Valid) {
        r.verdict = Verdict::Changed;
        r.changes.push(Change::Unknown);
        r.breaking.push(Change::Unknown);
    }
    out.sort_by_key(|r| r.end);
    Ok(out)
}

fn one(bytes: &[u8], password: Option<&str>, doc: &Document, f: &Field, certified: Option<ObjectId>) -> Report {
    let empty = Dictionary::new();
    let sig = f.value.as_ref().unwrap_or(&empty);
    let own = |d: &Dictionary, doc: &Document, k: &[u8]| d.get(k).map(|o| text(doc, o)).unwrap_or_default().chars().filter(|c| !c.is_control()).take(300).collect::<String>();
    let mut r = Report {
        field: f.name.clone(),
        page: f.page,
        purpose: if name_of(sig, b"SubFilter") == b"ETSI.RFC3161" { Purpose::Timestamp } else { Purpose::Approval },
        allowed: None,
        verdict: Verdict::Damaged,
        name: own(sig, doc, b"Name"),
        reason: own(sig, doc, b"Reason"),
        location: own(sig, doc, b"Location"),
        date: pdf_date(&own(sig, doc, b"M")),
        signer: None,
        stamp: None,
        hash: String::new(),
        changes: Vec::new(),
        breaking: Vec::new(),
        filled: Vec::new(),
        pages: Vec::new(),
        end: bytes.len(),
        current: false,
    };
    let format = match name_of(sig, b"SubFilter") {
        b"adbe.pkcs7.detached" | b"ETSI.CAdES.detached" => Format::Detached,
        b"adbe.pkcs7.sha1" => Format::Sha1,
        b"ETSI.RFC3161" => Format::Timestamp,
        _ => {
            r.verdict = Verdict::Unsupported;
            return r;
        }
    };
    let Some((cms, [a, b, end])) = covered(bytes, sig, doc) else { return r };
    r.end = end;
    r.current = bytes[end..].iter().all(|c| c.is_ascii_whitespace() || *c == 0);
    let Checked { seal, signer, stamp, signed_at, hash } = certcheck::check(format, &cms, &[&bytes[..a], &bytes[b..end]], r.date);
    (r.signer, r.stamp, r.hash) = (signer, stamp, hash);
    r.date = signed_at.or(r.date);
    r.verdict = match seal {
        Seal::Intact => Verdict::Valid,
        Seal::Broken => Verdict::Broken,
        Seal::Damaged => Verdict::Damaged,
        Seal::Unsupported => Verdict::Unsupported,
    };
    if r.verdict != Verdict::Valid {
        return r;
    }

    // La version signée fait foi : ce que dit le fichier actuel a pu être changé ensuite.
    let before = if r.current { None } else { Some(load(&bytes[..end], password)) };
    let then = match &before {
        None => doc,
        Some(Ok(d)) => d,
        Some(Err(_)) => {
            (r.changes, r.breaking) = (vec![Change::Unknown], vec![Change::Unknown]);
            r.verdict = Verdict::Changed;
            return r;
        }
    };
    // Le champ de cette signature, tel qu'il était quand elle a été faite.
    let own_field = signature_fields(then).into_iter().find(|x| x.value.as_ref().is_some_and(|v| covered(&bytes[..end], v, then).is_some_and(|(_, at)| at == [a, b, end])));
    let Some(Field { id, value: Some(sig), name, page }) = own_field else {
        r.verdict = Verdict::Damaged;
        return r;
    };
    (r.field, r.page) = (name, page.or(r.page));
    (r.name, r.reason, r.location) = (own(&sig, then, b"Name"), own(&sig, then, b"Reason"), own(&sig, then, b"Location"));
    if signed_at.is_none() && r.purpose != Purpose::Timestamp {
        r.date = pdf_date(&own(&sig, then, b"M"));
    }

    let (rule, locks) = rules(then, &sig);
    let value = then.get_dictionary(id).ok().and_then(|d| d.get(b"V").and_then(|v| v.as_reference()).ok());
    if rule.is_some() && (certified.is_none() || certified == value) {
        r.purpose = Purpose::Certification;
        r.allowed = rule.map(|p| if (1..=3).contains(&p) { p } else { 2 });
    }
    if r.current {
        return r;
    }
    let found = compare(then, doc);
    let locked = found.filled.iter().any(|n| locks.iter().any(|l| l.covers(n)));
    let allowed = |c: &Change| match c {
        Change::Archive => true,
        Change::Signed | Change::Filled => rule != Some(1) && !(locked && *c == Change::Filled),
        Change::Comments | Change::Bookmarks => rule.is_none_or(|p| p == 3),
        _ => false,
    };
    r.breaking = found.kinds.iter().copied().filter(|c| !allowed(c)).collect();
    r.changes = found.kinds.into_iter().collect();
    r.filled = found.filled.into_iter().take(30).collect();
    r.pages = found.pages.into_iter().take(200).collect();
    if !r.breaking.is_empty() {
        r.verdict = Verdict::Changed;
    }
    r
}

/// Champs verrouillés par une signature (/FieldMDP).
enum Lock {
    All,
    Only(Vec<String>),
    Except(Vec<String>),
}

impl Lock {
    fn covers(&self, field: &str) -> bool {
        // Un nom désigne aussi tous les champs qu'il contient.
        let within = |l: &[String]| l.iter().any(|n| field == n || field.strip_prefix(n.as_str()).is_some_and(|r| r.starts_with('.')));
        match self {
            Lock::All => true,
            Lock::Only(l) => within(l),
            Lock::Except(l) => !within(l),
        }
    }
}

/// Modifications permises par le signataire : niveau de certification (1 à 3) et champs verrouillés.
fn rules(doc: &Document, sig: &Dictionary) -> (Option<i64>, Vec<Lock>) {
    let refs: Vec<Object> = sig.get(b"Reference").ok().and_then(|r| doc.dereference(r).ok()).and_then(|(_, r)| r.as_array().ok().cloned()).unwrap_or_default();
    let (mut level, mut locks) = (None, Vec::new());
    for r in refs.iter().filter_map(|r| dict_at(doc, Some(r))) {
        let p = dict_at(doc, r.get(b"TransformParams").ok()).unwrap_or_default();
        match name_of(&r, b"TransformMethod") {
            b"DocMDP" => level = Some(p.get(b"P").and_then(|p| p.as_i64()).unwrap_or(2)),
            b"FieldMDP" => {
                let names = p.get(b"Fields").ok().and_then(|f| doc.dereference(f).ok()).and_then(|(_, f)| f.as_array().ok()).map(|f| f.iter().map(|n| text(doc, n)).collect()).unwrap_or_default();
                locks.push(match name_of(&p, b"Action") {
                    b"Include" => Lock::Only(names),
                    b"Exclude" => Lock::Except(names),
                    _ => Lock::All,
                });
            }
            _ => {}
        }
    }
    (level, locks)
}

/* ------------------------------------------------------------------ comparaison de deux versions */

#[derive(Default)]
struct Found {
    kinds: BTreeSet<Change>,
    filled: BTreeSet<String>,
    pages: BTreeSet<usize>,
}

type Pair = (ObjectId, ObjectId);

struct Compare<'a> {
    old: &'a Document,
    new: &'a Document,
    /// Paires d'objets déjà trouvées égales, tout ce qu'elles citent compris.
    equal: HashSet<Pair>,
    /// Catalogue, pages et leurs parents, communs aux deux versions : comparés à part, on ne les
    /// traverse pas. Leur numéro fait foi, pas leur /Type, que n'importe quel objet peut porter.
    nodes: HashSet<ObjectId>,
}

/// Catalogue, pages et nœuds de l'arbre des pages.
fn nodes(doc: &Document) -> (Option<ObjectId>, HashSet<ObjectId>) {
    let mut out = HashSet::new();
    for page in doc.page_iter() {
        let mut at = Some(page);
        while let Some(id) = at.filter(|id| out.insert(*id)) {
            at = doc.get_dictionary(id).and_then(|d| d.get(b"Parent")).and_then(|p| p.as_reference()).ok();
        }
    }
    let root = doc.trailer.get(b"Root").and_then(|r| r.as_reference()).ok();
    out.extend(root);
    (root, out)
}

const NOTHING: &Object = &Object::Null;

impl<'a> Compare<'a> {
    /// Deux objets disent-ils la même chose, tout ce qu'ils citent compris ?
    fn same(&mut self, a: &'a Object, b: &'a Object) -> bool {
        let mut met: HashSet<Pair> = HashSet::new();
        let mut todo = vec![(a, b)];
        while let Some((a, b)) = todo.pop() {
            let ids = (a.as_reference().ok(), b.as_reference().ok());
            if let (Some(x), Some(y)) = ids
                && (self.equal.contains(&(x, y)) || !met.insert((x, y)))
            {
                continue;
            }
            let a = self.old.dereference(a).map_or(NOTHING, |(_, o)| o);
            let b = self.new.dereference(b).map_or(NOTHING, |(_, o)| o);
            match (a, b) {
                (Object::Dictionary(x), Object::Dictionary(y)) => {
                    let node = |id: Option<ObjectId>| id.is_some_and(|id| self.nodes.contains(&id));
                    if node(ids.0) || node(ids.1) {
                        if ids.0 != ids.1 {
                            return false;
                        }
                    } else if !self.entries(x, y, &[], &mut todo) {
                        return false;
                    }
                }
                (Object::Stream(x), Object::Stream(y)) => {
                    let plain = |s: &lopdf::Stream| s.get_plain_content_with_limit(256 << 20).ok();
                    let coded = x.content == y.content;
                    if !coded && plain(x).zip(plain(y)).is_none_or(|(x, y)| x != y) {
                        return false;
                    }
                    let skip: &[&[u8]] = if coded { &[b"Length"] } else { &[b"Length", b"Filter", b"DecodeParms"] };
                    if !self.entries(&x.dict, &y.dict, skip, &mut todo) {
                        return false;
                    }
                }
                (Object::Array(x), Object::Array(y)) => {
                    if x.len() != y.len() {
                        return false;
                    }
                    todo.extend(x.iter().zip(y));
                }
                (Object::String(x, _), Object::String(y, _)) if x == y => {}
                (Object::Name(x), Object::Name(y)) if x == y => {}
                (Object::Boolean(x), Object::Boolean(y)) if x == y => {}
                (Object::Null, Object::Null) => {}
                // Un même nombre peut être réécrit avec moins de décimales.
                _ => match (number(a), number(b)) {
                    (Some(x), Some(y)) if (x - y).abs() <= 1e-3 + x.abs() * 1e-6 => {}
                    _ => return false,
                },
            }
        }
        self.equal.extend(met);
        true
    }

    /// Entrées de deux dictionnaires, à comparer. Une entrée absente vaut « null ».
    fn entries(&self, x: &'a Dictionary, y: &'a Dictionary, skip: &[&[u8]], todo: &mut Vec<(&'a Object, &'a Object)>) -> bool {
        // Rang dans la structure d'accessibilité : renuméroté quand on ajoute un commentaire.
        let skipped = |k: &[u8]| skip.contains(&k) || matches!(k, b"StructParent" | b"StructParents");
        for (k, v) in x.iter().filter(|(k, _)| !skipped(k)) {
            let other = y.get(k).unwrap_or(NOTHING);
            if matches!(other, Object::Null) && !matches!(self.old.dereference(v), Ok((_, Object::Null)) | Err(_)) {
                return false;
            }
            todo.push((v, other));
        }
        y.iter().filter(|(k, _)| !skipped(k) && !x.has(k)).all(|(_, v)| matches!(self.new.dereference(v), Ok((_, Object::Null)) | Err(_)))
    }

    /// Même dictionnaire, hors des clés citées ?
    fn alike(&mut self, x: &'a Dictionary, y: &'a Dictionary, skip: &[&[u8]]) -> bool {
        let mut todo = Vec::new();
        self.entries(x, y, skip, &mut todo) && todo.into_iter().all(|(a, b)| self.same(a, b))
    }

    fn key(&mut self, x: &'a Dictionary, y: &'a Dictionary, key: &[u8]) -> bool {
        self.same(x.get(key).unwrap_or(NOTHING), y.get(key).unwrap_or(NOTHING))
    }
}

/// Valeur propre ou héritée d'un nœud de l'arbre des pages.
fn page_value<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> &'a Object {
    let mut at = page;
    for _ in 0..64 {
        let Ok(d) = doc.get_dictionary(at) else { break };
        if let Ok(v) = d.get(key) {
            return v;
        }
        let Ok(p) = d.get(b"Parent").and_then(|p| p.as_reference()) else { break };
        at = p;
    }
    NOTHING
}

fn compare(old: &Document, new: &Document) -> Found {
    let mut f = Found::default();
    let ((root, tree), (_, tree2)) = (nodes(old), nodes(new));
    let mut c = Compare { old, new, equal: HashSet::new(), nodes: tree.intersection(&tree2).copied().collect() };
    let (before, after): (Vec<ObjectId>, Vec<ObjectId>) = (old.page_iter().collect(), new.page_iter().collect());
    if before != after || before.is_empty() {
        f.kinds.insert(Change::Pages);
    }

    // Contenu : tout ce que la page montre, sauf les annotations.
    const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
    let now: HashMap<ObjectId, usize> = after.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    // Nœuds de l'arbre des pages : une page peut s'en servir comme ressources.
    for id in tree.iter().filter(|id| !before.contains(id) && Some(**id) != root) {
        if let (Ok(x), Ok(y)) = (old.get_dictionary(*id), new.get_dictionary(*id))
            && !c.alike(x, y, &[b"Kids", b"Count", b"Parent", b"Resources", b"MediaBox", b"CropBox", b"Rotate"])
        {
            f.kinds.insert(Change::Content);
        }
    }
    let mut gone: HashMap<ObjectId, &Dictionary> = HashMap::new();
    let mut added: Vec<&Dictionary> = Vec::new();
    for page in &before {
        let Some(&at) = now.get(page) else { continue };
        let (Ok(x), Ok(y)) = (old.get_dictionary(*page), new.get_dictionary(*page)) else {
            f.kinds.insert(Change::Unknown);
            continue;
        };
        let skip: Vec<&[u8]> = [&b"Annots"[..], b"Parent", b"Tabs", b"LastModified", b"PieceInfo", b"Metadata", b"Thumb"].into_iter().chain(INHERITED).collect();
        if !c.alike(x, y, &skip) || !INHERITED.iter().all(|k| c.same(page_value(old, *page, k), page_value(new, *page, k))) {
            f.kinds.insert(Change::Content);
            f.pages.insert(at);
        }

        // Annotations : appariées par numéro d'objet ; celles écrites dans la page, par leur contenu.
        let list = |doc: &'_ Document| annots(doc, *page).0;
        let (la, lb) = (list(old), list(new));
        let ids = |l: &[Object]| l.iter().filter_map(|o| o.as_reference().ok()).collect::<HashSet<_>>();
        let (ia, ib) = (ids(&la), ids(&lb));
        for id in &ia {
            let Ok(x) = old.get_dictionary(*id) else { continue };
            match (ib.contains(id), new.get_dictionary(*id)) {
                (true, Ok(y)) => annotation(&mut c, &mut f, *id, x, y),
                _ => {
                    gone.insert(*id, x);
                }
            }
        }
        added.extend(ib.difference(&ia).filter_map(|id| new.get_dictionary(*id).ok()));
        let inline = |l: &[Object]| l.iter().filter(|o| o.as_dict().is_ok()).cloned().collect::<Vec<_>>();
        if inline(&la) != inline(&lb) {
            let widget = |l: &[Object]| l.iter().filter_map(|o| o.as_dict().ok()).filter(|d| is_widget(d)).cloned().collect::<Vec<_>>();
            f.kinds.insert(if widget(&la) == widget(&lb) { Change::Comments } else { Change::Fields });
        }
    }
    let signed_field = |doc: &Document, d: &Dictionary| name_of(d, b"FT") == b"Sig" || d.get(b"Parent").and_then(|p| p.as_reference()).is_ok_and(|p| inherited(doc, p, b"FT").is_some_and(|t| t.as_name().is_ok_and(|t| t == b"Sig")));
    // Les nouveaux champs de signature sont examinés plus loin, avec ce qui les remplit.
    for d in added.into_iter().filter(|d| !(is_widget(d) && signed_field(new, d))) {
        f.kinds.insert(if is_widget(d) { Change::Fields } else { Change::Comments });
    }
    for d in gone.values() {
        f.kinds.insert(match is_widget(d) {
            true if signed_field(old, d) && d.has(b"V") => Change::Signature,
            true => Change::Fields,
            false => Change::Comments,
        });
    }
    fields(&mut c, &mut f);

    // Le reste du document.
    match (old.catalog(), new.catalog()) {
        (Ok(x), Ok(y)) => {
            const QUIET: [&[u8]; 14] = [b"Pages", b"AcroForm", b"DSS", b"Metadata", b"Extensions", b"Version", b"Type", b"StructTreeRoot", b"MarkInfo", b"PieceInfo", b"Lang", b"Perms", b"PageMode", b"PageLayout"];
            const MARKS: [&[u8]; 3] = [b"Outlines", b"PageLabels", b"ViewerPreferences"];
            if !c.key(x, y, b"DSS") {
                f.kinds.insert(Change::Archive);
            }
            if !MARKS.iter().all(|k| c.key(x, y, k)) {
                f.kinds.insert(Change::Bookmarks);
            }
            let skip: Vec<&[u8]> = QUIET.into_iter().chain(MARKS).collect();
            if !c.alike(x, y, &skip) {
                f.kinds.insert(Change::Document);
            }
        }
        _ => {
            f.kinds.insert(Change::Unknown);
        }
    }
    f
}

/// Clés d'un champ qui changent quand on le remplit.
const FILLING: [&[u8]; 10] = [b"V", b"AP", b"AS", b"I", b"RV", b"F", b"M", b"P", b"Parent", b"Kids"];

/// Annotation présente dans les deux versions.
fn annotation<'a>(c: &mut Compare<'a>, f: &mut Found, id: ObjectId, x: &'a Dictionary, y: &'a Dictionary) {
    if !is_widget(x) || !is_widget(y) {
        if !c.alike(x, y, &[b"P", b"Parent", b"Popup", b"IRT"]) {
            f.kinds.insert(if is_widget(x) == is_widget(y) { Change::Comments } else { Change::Fields });
        }
        return;
    }
    let field = field_of(c.old, id);
    let done = inherited(c.old, field, b"V").is_some_and(|v| !matches!(v, Object::Null));
    let signature = inherited(c.old, field, b"FT").is_some_and(|t| t.as_name().is_ok_and(|t| t == b"Sig"));
    if signature && !done {
        // Emplacement vide : le signer peut changer ses réglages, pas sa place.
        if !c.key(x, y, b"Rect") {
            f.kinds.insert(Change::Fields);
        }
        return;
    }
    if !c.alike(x, y, &FILLING) {
        f.kinds.insert(if signature { Change::Signature } else { Change::Fields });
    }
    let looks = c.key(x, y, b"AP") || (!x.has(b"AP") && draws_nothing(c.new, y));
    if !looks || !c.key(x, y, b"AS") || !c.key(x, y, b"F") {
        if signature {
            f.kinds.insert(Change::Signature);
        } else {
            f.kinds.insert(Change::Filled);
            f.filled.insert(full_name(c.old, field));
        }
    }
}

/// Dessin vide, comme celui que PDFium donne aux champs qui n'en ont pas quand il enregistre.
fn draws_nothing(doc: &Document, widget: &Dictionary) -> bool {
    let Some(look) = dict_at(doc, widget.get(b"AP").ok()) else { return false };
    let Ok((_, Object::Stream(s))) = look.get(b"N").and_then(|n| doc.dereference(n)) else { return false };
    look.len() == 1 && s.get_plain_content_with_limit(4096).is_ok_and(|c| c.split(u8::is_ascii_whitespace).all(|w| matches!(w, b"" | b"q" | b"Q" | b"/Tx" | b"BMC" | b"EMC")))
}

/// Valeurs des champs, et champs apparus ou disparus.
fn fields(c: &mut Compare, f: &mut Found) {
    let (old, new) = (c.old, c.new);
    let kind = |doc: &Document, id: ObjectId| inherited(doc, id, b"FT").and_then(|t| t.as_name().ok().map(<[u8]>::to_vec)).unwrap_or_default();
    let (before, after) = (all_fields(old), all_fields(new));
    let known: HashSet<ObjectId> = before.iter().copied().collect();
    let still: HashSet<ObjectId> = after.iter().copied().collect();
    for id in &before {
        let (Ok(x), Ok(y), true) = (old.get_dictionary(*id), new.get_dictionary(*id), still.contains(id)) else {
            f.kinds.insert(if kind(old, *id) == b"Sig" && old.get_dictionary(*id).is_ok_and(|d| d.has(b"V")) { Change::Signature } else { Change::Fields });
            continue;
        };
        let signature = kind(old, *id) == b"Sig";
        if !c.key(x, y, b"V") {
            f.kinds.insert(match signature {
                true if x.get(b"V").and_then(|v| old.dereference(v)).is_ok_and(|(_, v)| !matches!(v, Object::Null)) => Change::Signature,
                true => stamped(new, y),
                false => {
                    f.filled.insert(full_name(old, *id));
                    Change::Filled
                }
            });
        }
        // Champ sans emplacement propre : ses réglages ne sont vus qu'ici.
        if !is_widget(x) && !signature && !c.alike(x, y, &FILLING) {
            f.kinds.insert(Change::Fields);
        }
    }
    for id in after.iter().filter(|id| !known.contains(id)) {
        f.kinds.insert(match new.get_dictionary(*id) {
            Ok(d) if kind(new, *id) == b"Sig" => stamped(new, d),
            _ => Change::Fields,
        });
    }
    let xfa = |doc: &'_ Document| doc.catalog().ok().and_then(|c| dict_at(doc, c.get(b"AcroForm").ok())).and_then(|f| f.get(b"XFA").ok().cloned());
    if xfa(old) != xfa(new) {
        f.kinds.insert(Change::Fields);
    }
}

/// Champ de signature rempli depuis : autre signataire, ou simple horodatage d'archivage.
fn stamped(doc: &Document, field: &Dictionary) -> Change {
    let v = dict_at(doc, field.get(b"V").ok()).unwrap_or_default();
    if name_of(&v, b"SubFilter") == b"ETSI.RFC3161" { Change::Archive } else { Change::Signed }
}
