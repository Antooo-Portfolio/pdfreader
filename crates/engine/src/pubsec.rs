//! Phase 2, « Protéger par certificat » : seules les personnes choisies ouvrent le document, avec la
//! clé privée de leur certificat, sans mot de passe à échanger (gestionnaire /Adobe.PubSec, ISO 32000-2, 7.6.5).
//!
//! La clé du fichier vient d'une graine placée dans des enveloppes CMS, une par niveau de droits, que
//! Windows ferme et ouvre ([`crate::certs`]). PDFium ne sait pas lire ces fichiers : le document est
//! déchiffré ici puis confié à PDFium sous une protection par mot de passe ordinaire, au mot de passe tiré
//! au hasard et connu de cette session seulement. Les droits de l'auteur et les limites des documents
//! protégés s'appliquent donc comme partout ailleurs, et rien n'est jamais écrit en clair sur le disque :
//! [`Seal::close`] rend sa protection d'origine à tout ce qui y va.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use lopdf::encryption::crypt_filters::{Aes128CryptFilter, Aes256CryptFilter, CryptFilter, Rc4CryptFilter};
use lopdf::xref::XrefEntry;
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, ObjectStream, Permissions, StringFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::certs::{self, Recipient, Source};
use crate::security::{Allowed, protect_with};

/// Longueur de la graine placée dans les enveloppes.
const SEED: usize = 20;
/// Droit de changer la protection, qui donne tous les autres.
const OWNER: u32 = 1 << 1;
/// Bits toujours à 1 ; certains lecteurs attendent aussi le premier.
const RESERVED: u32 = 0xFFFF_F0C1;

/// Qui pourra ouvrir le document.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sealing {
    /// L'auteur : tous les droits. Sans lui, il ne pourrait plus ouvrir son propre document.
    pub owners: Vec<Recipient>,
    pub readers: Vec<Recipient>,
    /// Ce que peuvent faire les lecteurs (absent : tout).
    pub allowed: Option<Allowed>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Method {
    Identity,
    Rc4,
    Aes128,
    Aes256,
}

impl Method {
    fn filter(self) -> Option<&'static dyn CryptFilter> {
        match self {
            Method::Identity => None,
            Method::Rc4 => Some(&Rc4CryptFilter),
            Method::Aes128 => Some(&Aes128CryptFilter),
            Method::Aes256 => Some(&Aes256CryptFilter),
        }
    }
}

/// Chiffrement d'une sorte de contenu (flux ou textes).
#[derive(Clone)]
struct Cipher {
    method: Method,
    key: Vec<u8>,
}

/// Protection par certificat d'un document ouvert : de quoi la remettre à chaque écriture.
#[derive(Clone)]
pub struct Seal {
    dict: Dictionary,
    streams: Cipher,
    strings: Cipher,
    metadata: bool,
    /// Droits de l'identité qui a ouvert le document (bits de la norme).
    rights: u32,
    /// Mot de passe de la copie de travail donnée à PDFium.
    pub password: String,
}

impl std::fmt::Debug for Seal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seal")
    }
}

impl Drop for Seal {
    fn drop(&mut self) {
        self.streams.key.fill(0);
        self.strings.key.fill(0);
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("aléa indisponible : {e}"))?;
    Ok(b)
}

fn secret() -> Result<String> {
    Ok(random::<24>()?.iter().map(|b| format!("{b:02x}")).collect())
}

/* ------------------------------------------------------------------ lecture */

const MASKED: &[u8] = b"Encrypx";

/// Le fichier est-il protégé par certificat ?
pub fn is_sealed(bytes: &[u8]) -> bool {
    let has = |needle: &[u8]| memchr::memmem::find(bytes, needle).is_some();
    has(b"/Adobe.PubSec") && has(b"/Encrypt")
}

/// lopdf refuse ce gestionnaire et ne garde pas ce qu'il ne sait pas déchiffrer : /Encrypt et /ObjStm (jamais
/// chiffrés eux-mêmes) changent de nom, de même longueur, le temps de la lecture.
fn masked(mut bytes: Vec<u8>) -> Vec<u8> {
    let at: Vec<usize> = memchr::memmem::find_iter(&bytes, b"/Encrypt").filter(|&i| !bytes.get(i + 8).is_some_and(u8::is_ascii_alphanumeric)).collect();
    for i in at {
        bytes[i + 7] = b'x';
    }
    let at: Vec<usize> = memchr::memmem::find_iter(&bytes, b"/ObjStm").collect();
    for i in at {
        bytes[i + 6] = b'x';
    }
    bytes
}


/// Enveloppes d'un dictionnaire de protection ou d'un de ses filtres.
fn envelopes(doc: &Document, holder: &Dictionary) -> Vec<Vec<u8>> {
    let Some(o) = holder.get(b"Recipients").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) else { return Vec::new() };
    match o {
        Object::Array(list) => list.iter().filter_map(|o| doc.dereference(o).ok()?.1.as_str().ok().map(<[u8]>::to_vec)).collect(),
        Object::String(s, _) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// Ce que donne une enveloppe ouverte : la graine et les droits.
struct Opened {
    seed: Vec<u8>,
    rights: u32,
}

/// Ouvre la première enveloppe destinée à l'une des identités. Erreurs : « certificate_required », celles de [`certs::unwrap`].
fn unlock(list: &[Vec<u8>], identity: Option<&Source>) -> Result<Opened> {
    for e in list {
        if let Some(c) = certs::unwrap(e, identity)? {
            if c.len() < SEED {
                bail!("unsupported");
            }
            let rights = c.get(SEED..SEED + 4).map_or(u32::MAX, |r| u32::from_be_bytes([r[0], r[1], r[2], r[3]]));
            return Ok(Opened { seed: c[..SEED].to_vec(), rights });
        }
    }
    bail!("certificate_required")
}

/// Clé du fichier : empreinte de la graine puis de toutes les enveloppes.
fn file_key(seed: &[u8], list: &[Vec<u8>], method: Method, length: usize, metadata: bool) -> Vec<u8> {
    let plain: &[u8] = if metadata { &[] } else { &[0xFF; 4] };
    let parts = || std::iter::once(seed).chain(list.iter().map(Vec::as_slice)).chain(std::iter::once(plain));
    let mut key = if method == Method::Aes256 {
        let mut h = Sha256::new();
        parts().for_each(|p| h.update(p));
        h.finalize().to_vec()
    } else {
        certs::sha1(&parts().flatten().copied().collect::<Vec<u8>>())
    };
    key.truncate(length);
    key
}

/// Valeur d'une entrée, référence suivie.
fn entry<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    doc.dereference(d.get(key).ok()?).ok().map(|(_, o)| o)
}

/// Un des deux chiffrements du document, avant l'ouverture de ses enveloppes.
struct Locked {
    method: Method,
    length: usize,
    metadata: bool,
    envelopes: Vec<Vec<u8>>,
}

impl Locked {
    /// `which` : /StmF (flux) ou /StrF (textes).
    fn read(doc: &Document, dict: &Dictionary, which: &[u8]) -> Result<Locked> {
        let number = |d: &Dictionary, k: &[u8]| entry(doc, d, k).and_then(|o| o.as_i64().ok());
        // Longueur de clé, en bits ou en octets selon les logiciels.
        let length = |n: Option<i64>, default: usize| n.map_or(default, |n| if n >= 40 { n as usize / 8 } else { n.max(0) as usize }).clamp(5, 16);
        let flag = |d: &Dictionary| entry(doc, d, b"EncryptMetadata").and_then(|o| o.as_bool().ok());
        match number(dict, b"V") {
            Some(v @ (1 | 2)) => Ok(Locked { method: Method::Rc4, length: if v == 1 { 5 } else { length(number(dict, b"Length"), 5) }, metadata: true, envelopes: envelopes(doc, dict) }),
            Some(4 | 5) => {
                let name = entry(doc, dict, which).and_then(|o| o.as_name().ok()).unwrap_or(b"Identity");
                if name == b"Identity" {
                    return Ok(Locked { method: Method::Identity, length: 0, metadata: true, envelopes: Vec::new() });
                }
                let filter = entry(doc, dict, b"CF").and_then(|o| o.as_dict().ok()).and_then(|cf| entry(doc, cf, name)).and_then(|o| o.as_dict().ok()).context("unsupported")?;
                let (method, length) = match entry(doc, filter, b"CFM").and_then(|o| o.as_name().ok()) {
                    Some(b"V2") => (Method::Rc4, length(number(filter, b"Length").or_else(|| number(dict, b"Length")), 16)),
                    Some(b"AESV2") => (Method::Aes128, 16),
                    Some(b"AESV3") => (Method::Aes256, 32),
                    _ => bail!("unsupported"),
                };
                let mut list = envelopes(doc, filter);
                if list.is_empty() {
                    list = envelopes(doc, dict);
                }
                Ok(Locked { method, length, metadata: flag(filter).or_else(|| flag(dict)).unwrap_or(true), envelopes: list })
            }
            _ => bail!("unsupported"),
        }
    }

    fn cipher(&self, o: &Opened) -> Cipher {
        if self.method == Method::Identity {
            return Cipher { method: Method::Identity, key: Vec::new() };
        }
        Cipher { method: self.method, key: file_key(&o.seed, &self.envelopes, self.method, self.length, self.metadata) }
    }
}

/// Copie de `o` sans référence, pour la remettre dans un autre fichier.
fn detached(doc: &Document, o: &Object, depth: u8) -> Object {
    let o = doc.dereference(o).map_or(&Object::Null, |(_, o)| o);
    match o {
        _ if depth > 8 => Object::Null,
        Object::Array(l) => Object::Array(l.iter().map(|o| detached(doc, o, depth + 1)).collect()),
        Object::Dictionary(d) => Object::Dictionary(d.iter().map(|(k, o)| (k.clone(), detached(doc, o, depth + 1))).collect()),
        o => o.clone(),
    }
}

/// Ouvre un document protégé par certificat : la copie de travail pour PDFium et la protection à remettre.
/// `identity` : celle d'un fichier ; sinon, celles de Windows. `known` : la protection déjà ouverte dans cette
/// session, réutilisée si le fichier l'a gardée. Erreurs : « certificate_required », « unsupported », « wrong_key »
/// et celles de l'identité.
pub fn open(bytes: Vec<u8>, identity: Option<&Source>, known: Option<&Seal>) -> Result<(Vec<u8>, Seal)> {
    let mut doc = Document::load_mem(&masked(bytes)).context("lecture du document")?;
    let place = doc.trailer.remove(MASKED).context("unsupported")?;
    let Object::Dictionary(mut dict) = detached(&doc, &place, 0) else { bail!("unsupported") };
    if let Ok(id) = place.as_reference() {
        doc.objects.remove(&id);
    }
    // Code d'intégrité du fichier (ISO 32004) : faux dès que le document est réécrit.
    doc.trailer.remove(b"AuthCode");
    dict.remove(b"KDFSalt");
    let seal = match known.filter(|k| k.dict == dict) {
        Some(k) => k.clone(),
        None => {
            let (streams, strings) = (Locked::read(&doc, &dict, b"StmF")?, Locked::read(&doc, &dict, b"StrF")?);
            let main = if streams.method == Method::Identity { &strings } else { &streams };
            if main.method == Method::Identity || main.envelopes.is_empty() {
                bail!("unsupported");
            }
            let opened = unlock(&main.envelopes, identity)?;
            // Une carte à puce ne demande son code qu'une fois : les deux chiffrements ont presque toujours les mêmes enveloppes.
            let strings = if strings.method == Method::Identity || strings.envelopes == main.envelopes { strings.cipher(&opened) } else { strings.cipher(&unlock(&strings.envelopes, identity)?) };
            Seal { dict, streams: streams.cipher(&opened), strings, metadata: main.metadata, rights: opened.rights, password: secret()? }
        }
    };
    seal.walk(&mut doc, false);
    unpack(&mut doc);
    if doc.catalog().is_err() {
        bail!("wrong_key");
    }
    let work = seal.working_copy(doc)?;
    Ok((work, seal))
}

/// Range à leur place les objets regroupés dans des flux (/ObjStm), une fois ceux-ci déchiffrés.
fn unpack(doc: &mut Document) {
    let mut inside: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (&n, e) in &doc.reference_table.entries {
        if let XrefEntry::Compressed { container, .. } = e {
            inside.entry(*container).or_default().push(n);
        }
    }
    for (container, numbers) in inside {
        let Some(Object::Stream(mut s)) = doc.objects.remove(&(container, 0)) else { continue };
        s.dict.set("Type", Object::Name(b"ObjStm".to_vec()));
        let Ok(mut held) = ObjectStream::new(&s) else { continue };
        for n in numbers {
            if let Some(o) = held.objects.remove(&(n, 0)) {
                doc.objects.insert((n, 0), o);
            }
        }
    }
    // Ceux d'anciennes versions du fichier ne servent plus.
    doc.objects.retain(|_, o| !o.as_stream().is_ok_and(|s| s.dict.has_type(b"ObjStx") || s.dict.has_type(b"XRef")));
    doc.max_id = doc.max_id.max(doc.objects.keys().next_back().map_or(0, |id| id.0));
}

/* ------------------------------------------------------------------ chiffrement */

impl Seal {
    /// Protection neuve (AES-256), pour les personnes choisies.
    pub fn new(to: &Sealing) -> Result<Seal> {
        if to.readers.is_empty() && to.owners.is_empty() {
            bail!("no_recipient");
        }
        let limited = to.allowed.map(|a| a.flags().bits() as u32 | RESERVED);
        // Une enveloppe par niveau de droits, celle des droits complets d'abord : qui est dans les deux a tous les droits.
        let mut full: Vec<&Recipient> = to.owners.iter().collect();
        let mut groups = Vec::new();
        match limited {
            None => full.extend(&to.readers),
            Some(l) if !to.readers.is_empty() => groups.push((to.readers.iter().collect::<Vec<_>>(), l)),
            Some(_) => {}
        }
        if !full.is_empty() {
            groups.insert(0, (full, Permissions::all().bits() as u32 | OWNER | RESERVED));
        }
        let mut seed = random::<SEED>()?;
        let mut list = Vec::new();
        for (people, rights) in &groups {
            let mut content = seed.to_vec();
            content.extend(rights.to_be_bytes());
            list.push(certs::wrap(people, &content)?);
            content.fill(0);
        }
        let key = file_key(&seed, &list, Method::Aes256, 32, true);
        seed.fill(0);
        let name = |n: &[u8]| Object::Name(n.to_vec());
        let filter = Dictionary::from_iter([
            ("Type", name(b"CryptFilter")),
            ("CFM", name(b"AESV3")),
            ("AuthEvent", name(b"DocOpen")),
            ("Length", Object::Integer(256)),
            ("EncryptMetadata", Object::Boolean(true)),
            ("Recipients", Object::Array(list.into_iter().map(|e| Object::String(e, StringFormat::Hexadecimal)).collect())),
        ]);
        let dict = Dictionary::from_iter([
            ("Filter", name(b"Adobe.PubSec")),
            ("SubFilter", name(b"adbe.pkcs7.s5")),
            ("V", Object::Integer(5)),
            ("Length", Object::Integer(256)),
            ("EncryptMetadata", Object::Boolean(true)),
            ("CF", Object::Dictionary(Dictionary::from_iter([("DefaultCryptFilter", Object::Dictionary(filter))]))),
            ("StmF", name(b"DefaultCryptFilter")),
            ("StrF", name(b"DefaultCryptFilter")),
        ]);
        let cipher = Cipher { method: Method::Aes256, key };
        Ok(Seal { dict, streams: cipher.clone(), strings: cipher, metadata: true, rights: u32::MAX, password: secret()? })
    }

    /// Remet la protection par certificat : `work` est la copie de travail, telle que PDFium l'a enregistrée, ou un document en clair.
    pub fn close(&self, work: &[u8]) -> Result<Vec<u8>> {
        let options = LoadOptions { password: Some(self.password.clone()), ..Default::default() };
        let mut doc = Document::load_mem_with_options(work, options).context("relecture du document")?;
        if doc.trailer.has(b"Encrypt") {
            bail!("copie de travail illisible");
        }
        doc.encryption_state = None;
        doc.objects.retain(|_, o| !o.as_stream().is_ok_and(|s| s.dict.has_type(b"ObjStm") || s.dict.has_type(b"XRef")));
        self.walk(&mut doc, true);
        let id = doc.add_object(Object::Dictionary(self.dict.clone()));
        doc.trailer.set("Encrypt", Object::Reference(id));
        if self.streams.method == Method::Aes256 && doc.version.as_str() < "1.7" {
            doc.version = "1.7".into();
        }
        let mut out = Vec::new();
        doc.save_to(&mut out).context("écriture du document protégé")?;
        Ok(out)
    }

    /// Protection par mot de passe équivalente, mêmes droits, pour PDFium.
    fn working_copy(&self, doc: Document) -> Result<Vec<u8>> {
        if self.rights & OWNER != 0 {
            return protect_with(doc, &self.password, &self.password, Permissions::all());
        }
        protect_with(doc, &self.password, &secret()?, Permissions::from_bits_truncate(u64::from(self.rights)))
    }

    fn walk(&self, doc: &mut Document, encrypt: bool) {
        for (&id, o) in &mut doc.objects {
            self.change(id, o, encrypt);
        }
    }

    /// Un texte ou un flux qui ne se déchiffre pas reste tel quel : le reste du document s'ouvre.
    fn bytes(&self, cipher: &Cipher, id: ObjectId, data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
        let f = cipher.method.filter()?;
        let key = f.compute_key(&cipher.key, id).ok()?;
        if encrypt { f.encrypt(&key, data) } else { f.decrypt(&key, data) }.ok()
    }

    fn change(&self, id: ObjectId, o: &mut Object, encrypt: bool) {
        match o {
            Object::String(s, _) => {
                if let Some(b) = self.bytes(&self.strings, id, s, encrypt) {
                    *s = b;
                }
            }
            Object::Array(l) => l.iter_mut().for_each(|o| self.change(id, o, encrypt)),
            Object::Dictionary(d) => self.change_dictionary(id, d, encrypt),
            Object::Stream(s) => {
                // La table des objets n'est jamais chiffrée.
                if s.dict.has_type(b"XRef") {
                    return;
                }
                self.change_dictionary(id, &mut s.dict, encrypt);
                // Filtre propre à ce flux : sans chiffrement (seul cas courant).
                let apart = s.filters().is_ok_and(|f| f.contains(&&b"Crypt"[..]));
                if apart || (!self.metadata && s.dict.has_type(b"Metadata")) {
                    return;
                }
                if let Some(b) = self.bytes(&self.streams, id, &s.content, encrypt) {
                    s.set_content(b);
                }
            }
            _ => {}
        }
    }

    /// La valeur d'une signature reste en clair.
    fn change_dictionary(&self, id: ObjectId, d: &mut Dictionary, encrypt: bool) {
        let signature = d.has_type(b"Sig") || d.has_type(b"DocTimeStamp") || (d.has(b"ByteRange") && d.has(b"Contents"));
        for (k, o) in d.iter_mut() {
            if !(signature && k == b"Contents") {
                self.change(id, o, encrypt);
            }
        }
    }
}
