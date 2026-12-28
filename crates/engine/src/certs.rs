//! Phase 2, « Signer avec un certificat » : identités numériques de Windows.
//!
//! Tout le chiffrement est fait par Windows : certificats de l'utilisateur (magasin « Personnel »,
//! cartes à puce comprises), fichiers .pfx / .p12 (la clé n'est jamais copiée sur l'ordinateur) et
//! identités auto-signées créées ici. Rien ne passe par le réseau.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Security::Cryptography::*;
use windows::core::{BOOL, HSTRING, PCWSTR, PSTR, PWSTR, w};

/// Identité proposée à l'utilisateur.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    /// Empreinte SHA-1 du certificat (sa clé dans le magasin de Windows).
    pub id: String,
    pub name: String,
    pub issuer: String,
    /// Période de validité, en millisecondes depuis 1970.
    pub from: i64,
    pub until: i64,
    pub self_signed: bool,
    /// Pourquoi elle ne peut pas signer : « expired », « not_yet » ou « usage ».
    pub problem: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Source {
    /// Certificat du magasin de l'utilisateur.
    Store { id: String },
    /// Fichier .pfx ou .p12, protégé par un mot de passe.
    File { path: PathBuf, password: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewIdentity {
    pub name: String,
    #[serde(default)]
    pub organization: String,
    #[serde(default)]
    pub email: String,
    /// Fichier .pfx à écrire et son mot de passe ; sinon, magasin de Windows.
    pub file: Option<(PathBuf, String)>,
}

pub(crate) const ENCODING: CERT_QUERY_ENCODING_TYPE = CERT_QUERY_ENCODING_TYPE(X509_ASN_ENCODING.0 | PKCS_7_ASN_ENCODING.0);
const YEARS: i64 = 5;
const DAY: i64 = 86_400_000;

/* ------------------------------------------------------------------ temps */

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Inverse de [`civil`] ; `None` pour une date impossible.
pub fn from_civil([y, m, d, h, mi, s]: [i64; 6]) -> Option<i64> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0..=60).contains(&s) {
        return None;
    }
    let y = y - i64::from(m <= 2);
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((days * 86_400 + h * 3600 + mi * 60 + s) * 1000)
}

/// Année, mois, jour, heure, minute, seconde (temps universel).
pub fn civil(ms: i64) -> [i64; 6] {
    let (days, s) = (ms.div_euclid(DAY), ms.rem_euclid(DAY) / 1000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    [yoe + era * 400 + i64::from(month <= 2), month, doy - (153 * mp + 2) / 5 + 1, s / 3600, s / 60 % 60, s % 60]
}

pub(crate) fn ms_of(t: FILETIME) -> i64 {
    (((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64) / 10_000 - 11_644_473_600_000
}

/* ------------------------------------------------------------------ objets de Windows */

pub(crate) struct Store(pub(crate) HCERTSTORE);

impl Drop for Store {
    fn drop(&mut self) {
        let _ = unsafe { CertCloseStore(Some(self.0), 0) };
    }
}

pub(crate) struct Cert(pub(crate) *const CERT_CONTEXT);

impl Drop for Cert {
    fn drop(&mut self) {
        let _ = unsafe { CertFreeCertificateContext(Some(self.0)) };
    }
}

impl Cert {
    pub(crate) fn copy_of(c: *const CERT_CONTEXT) -> Cert {
        Cert(unsafe { CertDuplicateCertificateContext(Some(c)) })
    }
    pub(crate) fn der(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts((*self.0).pbCertEncoded, (*self.0).cbCertEncoded as usize) }
    }
    pub(crate) fn info(&self) -> &CERT_INFO {
        unsafe { &*(*self.0).pCertInfo }
    }
    fn property(&self, id: u32) -> Option<Vec<u8>> {
        let mut n = 0u32;
        unsafe { CertGetCertificateContextProperty(self.0, id, None, &mut n) }.ok()?;
        let mut v = vec![0u8; n as usize];
        unsafe { CertGetCertificateContextProperty(self.0, id, Some(v.as_mut_ptr() as *mut c_void), &mut n) }.ok()?;
        v.truncate(n as usize);
        Some(v)
    }
    fn has_key(&self) -> bool {
        [CERT_KEY_PROV_INFO_PROP_ID, CERT_KEY_CONTEXT_PROP_ID, CERT_NCRYPT_KEY_HANDLE_PROP_ID].into_iter().any(|p| {
            let mut n = 0u32;
            unsafe { CertGetCertificateContextProperty(self.0, p, None, &mut n) }.is_ok()
        })
    }
    pub(crate) fn label(&self, flags: u32) -> String {
        let mut buf = [0u16; 512];
        let n = unsafe { CertGetNameStringW(self.0, CERT_NAME_SIMPLE_DISPLAY_TYPE, flags, None, Some(&mut buf)) } as usize;
        String::from_utf16_lossy(&buf[..n.saturating_sub(1)])
    }
    pub(crate) fn identity(&self) -> Identity {
        let i = self.info();
        let (from, until, now) = (ms_of(i.NotBefore), ms_of(i.NotAfter), now_ms());
        let mut usage = [0u8; 1];
        // Sans restriction d'usage, tout est permis.
        let limited = unsafe { CertGetIntendedKeyUsage(X509_ASN_ENCODING, i, &mut usage) }.is_ok();
        let signs = !limited || u32::from(usage[0]) & (CERT_DIGITAL_SIGNATURE_KEY_USAGE | CERT_NON_REPUDIATION_KEY_USAGE) != 0;
        let blob = |b: &CRYPT_INTEGER_BLOB| if b.cbData == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(b.pbData, b.cbData as usize) } };
        Identity {
            id: self.property(CERT_HASH_PROP_ID).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect(),
            name: self.label(0),
            issuer: self.label(CERT_NAME_ISSUER_FLAG),
            from,
            until,
            self_signed: blob(&i.Subject) == blob(&i.Issuer),
            problem: if now > until {
                Some("expired")
            } else if now < from {
                Some("not_yet")
            } else if !signs {
                Some("usage")
            } else {
                None
            },
        }
    }
}

pub(crate) fn certs_in(store: &Store) -> Vec<Cert> {
    let mut out = Vec::new();
    let mut at: *const CERT_CONTEXT = std::ptr::null();
    loop {
        at = unsafe { CertEnumCertificatesInStore(store.0, (!at.is_null()).then_some(at)) };
        if at.is_null() {
            return out;
        }
        out.push(Cert::copy_of(at));
    }
}

fn memory_store() -> Result<HCERTSTORE> {
    unsafe { CertOpenStore(CERT_STORE_PROV_MEMORY, ENCODING, None, CERT_OPEN_STORE_FLAGS(0), None) }.context("magasin en mémoire")
}

/// Pendant les scénarios de test : magasin en mémoire, jamais les certificats de l'utilisateur.
fn testing() -> bool {
    std::env::var("PDFREADER_E2E").is_ok()
}

fn my_store() -> Result<Store> {
    if testing() {
        static TEST: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let kept = *TEST.get_or_init(|| memory_store().map_or(0, |s| s.0 as usize));
        return Ok(Store(unsafe { CertDuplicateStore(HCERTSTORE(kept as *mut c_void)) }));
    }
    unsafe { CertOpenSystemStoreW(None, w!("MY")) }.map(Store).context("magasin de certificats")
}

/* ------------------------------------------------------------------ identités */

/// Certificats de l'utilisateur qui ont une clé privée ; ceux qui peuvent signer d'abord.
pub fn list() -> Result<Vec<Identity>> {
    let mut out: Vec<Identity> = certs_in(&my_store()?).iter().filter(|c| c.has_key()).map(Cert::identity).filter(|i| i.problem != Some("usage")).collect();
    out.sort_by(|a, b| a.problem.is_some().cmp(&b.problem.is_some()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then(b.until.cmp(&a.until)));
    Ok(out)
}

/// Certificat prêt à signer, avec les certificats de ceux qui l'ont émis.
pub struct Signer {
    cert: Cert,
    chain: Vec<Cert>,
    // Libéré après les certificats.
    _store: Store,
}

pub(crate) fn code(e: &windows::core::Error) -> u32 {
    e.code().0 as u32
}

/// Cette identité est-elle une de celles de l'utilisateur (certificat et clé) ?
pub(crate) fn is_mine(id: &str) -> bool {
    my_store().is_ok_and(|s| certs_in(&s).iter().any(|c| c.has_key() && c.identity().id == id))
}

/// Ouvre une identité. Erreurs : « wrong_password », « bad_file », « no_key », « not_found ».
pub fn open(source: &Source) -> Result<Signer> {
    let (store, cert) = match source {
        Source::Store { id } => {
            let store = my_store()?;
            let cert = certs_in(&store).into_iter().find(|c| c.has_key() && c.identity().id == *id).context("not_found")?;
            (store, cert)
        }
        Source::File { path, password } => {
            if std::fs::metadata(path).context("bad_file")?.len() > 10_000_000 {
                bail!("bad_file");
            }
            let mut bytes = std::fs::read(path).context("bad_file")?;
            let blob = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_mut_ptr() };
            // La clé reste en mémoire : rien n'est installé dans Windows.
            let flags = CRYPT_KEY_FLAGS(PKCS12_NO_PERSIST_KEY.0 | PKCS12_ALWAYS_CNG_KSP.0);
            let store = unsafe { PFXImportCertStore(&blob, &HSTRING::from(password.as_str()), flags) }.map(Store).map_err(|e| anyhow::anyhow!(if code(&e) == 0x8007_0056 { "wrong_password" } else { "bad_file" }))?;
            let cert = certs_in(&store).into_iter().find(Cert::has_key).context("no_key")?;
            (store, cert)
        }
    };
    let chain = chain_of(&cert, &store);
    Ok(Signer { cert, chain, _store: store })
}

/// Le certificat et ceux de ses émetteurs, sans aller sur le réseau.
fn chain_of(cert: &Cert, extra: &Store) -> Vec<Cert> {
    let para = CERT_CHAIN_PARA { cbSize: size_of::<CERT_CHAIN_PARA>() as u32, ..Default::default() };
    let mut ctx: *mut CERT_CHAIN_CONTEXT = std::ptr::null_mut();
    let mut out = vec![Cert::copy_of(cert.0)];
    if unsafe { CertGetCertificateChain(None, cert.0, None, Some(extra.0), &para, CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL, None, &mut ctx) }.is_ok() && !ctx.is_null() {
        unsafe {
            if (*ctx).cChain > 0 {
                let c = &**(*ctx).rgpChain;
                for i in 1..c.cElement as usize {
                    out.push(Cert::copy_of((**c.rgpElement.add(i)).pCertContext));
                }
            }
            CertFreeCertificateChain(ctx);
        }
    }
    out
}

/* ------------------------------------------------------------------ enveloppes */

/// Personne qui pourra ouvrir un document : son certificat, sans sa clé.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Recipient {
    /// Identité de l'utilisateur, dans Windows.
    Store { id: String },
    /// Fichier .cer, .crt ou .pem.
    File { path: PathBuf },
}

/// Certificat d'un fichier, en DER ou en texte (PEM). Erreur : « bad_certificate ».
fn read_certificate(path: &Path) -> Result<Cert> {
    if std::fs::metadata(path).context("bad_certificate")?.len() > 1_000_000 {
        bail!("bad_certificate");
    }
    let bytes = std::fs::read(path).context("bad_certificate")?;
    let der = if bytes.first() == Some(&0x30) {
        bytes
    } else {
        // Texte, avec ou sans ses lignes « BEGIN CERTIFICATE ».
        let text: Vec<u16> = String::from_utf8_lossy(&bytes).encode_utf16().collect();
        let mut n = 0u32;
        unsafe { CryptStringToBinaryW(&text, CRYPT_STRING_BASE64_ANY, None, &mut n, None, None) }.context("bad_certificate")?;
        let mut out = vec![0u8; n as usize];
        unsafe { CryptStringToBinaryW(&text, CRYPT_STRING_BASE64_ANY, Some(out.as_mut_ptr()), &mut n, None, None) }.context("bad_certificate")?;
        out.truncate(n as usize);
        out
    };
    let c = unsafe { CertCreateCertificateContext(X509_ASN_ENCODING, &der) };
    if c.is_null() {
        bail!("bad_certificate");
    }
    Ok(Cert(c))
}

/// Peut-on chiffrer pour ce certificat ? Clé RSA seulement : les autres ne s'ouvrent pas dans tous les lecteurs. Un
/// certificat délivré pour signer seulement est refusé (la carte qui porte sa clé ne saurait pas ouvrir le document) ;
/// auto-signé, il est accepté : les identités créées par PDFReader jusqu'à la 0.25 ne disaient que « signature ».
fn receives(c: &Cert) -> Option<&'static str> {
    let i = c.info();
    let oid = i.SubjectPublicKeyInfo.Algorithm.pszObjId;
    if oid.is_null() || unsafe { std::ffi::CStr::from_ptr(oid.0 as *const std::ffi::c_char) }.to_bytes() != b"1.2.840.113549.1.1.1" {
        return Some("usage");
    }
    let mut usage = [0u8; 1];
    let limited = unsafe { CertGetIntendedKeyUsage(X509_ASN_ENCODING, i, &mut usage) }.is_ok();
    let who = c.identity();
    match who.problem {
        Some(p @ ("expired" | "not_yet")) => Some(p),
        _ if limited && !who.self_signed && u32::from(usage[0]) & CERT_KEY_ENCIPHERMENT_KEY_USAGE == 0 => Some("usage"),
        _ => None,
    }
}

fn recipient(r: &Recipient) -> Result<Cert> {
    match r {
        Recipient::Store { id } => certs_in(&my_store()?).into_iter().find(|c| c.identity().id == *id).context("not_found"),
        Recipient::File { path } => read_certificate(path),
    }
}

/// Certificat d'un destinataire, et pourquoi il ne peut pas recevoir de document (« expired », « not_yet », « usage »).
pub fn describe(r: &Recipient) -> Result<Identity> {
    let c = recipient(r)?;
    Ok(Identity { problem: receives(&c), ..c.identity() })
}

/// Ferme une enveloppe que seules ces personnes ouvriront.
pub(crate) fn wrap(people: &[&Recipient], content: &[u8]) -> Result<Vec<u8>> {
    let list = people.iter().map(|r| recipient(r)).collect::<Result<Vec<_>>>()?;
    if let Some(p) = list.iter().find_map(receives) {
        bail!("cannot_receive: {p}");
    }
    let to: Vec<*const CERT_CONTEXT> = list.iter().map(|c| c.0).collect();
    let para = CRYPT_ENCRYPT_MESSAGE_PARA {
        cbSize: size_of::<CRYPT_ENCRYPT_MESSAGE_PARA>() as u32,
        dwMsgEncodingType: ENCODING.0,
        ContentEncryptionAlgorithm: CRYPT_ALGORITHM_IDENTIFIER { pszObjId: PSTR(szOID_NIST_AES256_CBC.0 as *mut u8), ..Default::default() },
        ..Default::default()
    };
    let mut n = 0u32;
    unsafe { CryptEncryptMessage(&para, &to, Some(content), None, &mut n) }.context("enveloppe")?;
    let mut out = vec![0u8; n as usize];
    unsafe { CryptEncryptMessage(&para, &to, Some(content), Some(out.as_mut_ptr()), &mut n) }.context("enveloppe")?;
    out.truncate(n as usize);
    Ok(out)
}

/// Ouvre une enveloppe avec l'identité donnée, ou celles de Windows ; `None` : elle n'est destinée à aucune.
/// Erreurs : « cancelled », « no_key », celles de [`open`].
pub(crate) fn unwrap(envelope: &[u8], identity: Option<&Source>) -> Result<Option<Vec<u8>>> {
    let held;
    let mine;
    let store = match identity {
        Some(s) => {
            held = open(s)?;
            held._store.0
        }
        None => {
            mine = my_store()?;
            mine.0
        }
    };
    let mut stores = [store];
    let para = CRYPT_DECRYPT_MESSAGE_PARA { cbSize: size_of::<CRYPT_DECRYPT_MESSAGE_PARA>() as u32, dwMsgAndCertEncodingType: ENCODING.0, cCertStore: 1, rghCertStore: stores.as_mut_ptr() };
    // Le contenu est plus court que l'enveloppe : un seul appel, une carte à puce ne demande son code qu'une fois.
    let mut out = vec![0u8; envelope.len()];
    let mut n = out.len() as u32;
    match unsafe { CryptDecryptMessage(&para, envelope, Some(out.as_mut_ptr()), Some(&mut n), None) } {
        Ok(()) => {
            out.truncate(n as usize);
            Ok(Some(out))
        }
        Err(e) => match code(&e) {
            // CRYPT_E_NO_DECRYPT_CERT, CRYPT_E_RECIPIENT_NOT_FOUND
            0x8009_200C | 0x8009_100B => Ok(None),
            0x8010_006E | 0x8007_04C7 | 0x8009_0036 => bail!("cancelled"),
            0x8009_000D | 0x8009_0016 | 0x8009_200B | 0x8010_000C | 0x8010_0069 => bail!("no_key"),
            _ => bail!("enveloppe illisible : {e}"),
        },
    }
}

/// Enregistre le certificat d'une identité, sans sa clé : à donner à ceux qui veulent chiffrer pour elle.
pub fn save_public(source: &Source, path: &Path) -> Result<()> {
    let s = open(source)?;
    crate::atomic_write(path, |f| {
        use std::io::Write;
        Ok(f.write_all(s.cert.der())?)
    })
}

/// SHA-1, encore demandé par les documents protégés avant l'AES-256.
pub(crate) fn sha1(data: &[u8]) -> Vec<u8> {
    let mut out = [0u8; 20];
    let _ = unsafe { BCryptHash(BCRYPT_SHA1_ALG_HANDLE, None, data, &mut out) };
    out.to_vec()
}

/// Objet DER : étiquette, longueur, contenu.
fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let n = body.len();
    let mut out = vec![tag];
    match n {
        0..=127 => out.push(n as u8),
        128..=255 => out.extend([0x81, n as u8]),
        _ => out.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend_from_slice(body);
    out
}

impl Signer {
    pub fn identity(&self) -> Identity {
        self.cert.identity()
    }

    /// Place à réserver pour la signature, largement comptée.
    pub fn room(&self) -> usize {
        self.chain.iter().map(|c| c.der().len()).sum::<usize>() + 8192
    }

    /// Signature CMS détachée de `parts` mis bout à bout, au format CAdES (PAdES niveau B) : le
    /// certificat du signataire est lui-même couvert par la signature.
    pub fn sign(&self, parts: &[&[u8]]) -> Result<Vec<u8>> {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(self.cert.der());
        let mut attr = der(0x30, &der(0x30, &der(0x30, &der(0x04, &hash))));
        let mut value = CRYPT_INTEGER_BLOB { cbData: attr.len() as u32, pbData: attr.as_mut_ptr() };
        let mut signed = CRYPT_ATTRIBUTE { pszObjId: PSTR(c"1.2.840.113549.1.9.16.2.47".as_ptr() as *mut u8), cValue: 1, rgValue: &mut value };
        let mut certs: Vec<*mut CERT_CONTEXT> = self.chain.iter().map(|c| c.0 as *mut CERT_CONTEXT).collect();
        let para = CRYPT_SIGN_MESSAGE_PARA {
            cbSize: size_of::<CRYPT_SIGN_MESSAGE_PARA>() as u32,
            dwMsgEncodingType: ENCODING.0,
            pSigningCert: self.cert.0,
            HashAlgorithm: CRYPT_ALGORITHM_IDENTIFIER { pszObjId: PSTR(szOID_NIST_sha256.0 as *mut u8), ..Default::default() },
            cMsgCert: certs.len() as u32,
            rgpMsgCert: certs.as_mut_ptr(),
            cAuthAttr: 1,
            rgAuthAttr: &mut signed,
            ..Default::default()
        };
        let (data, sizes): (Vec<*const u8>, Vec<u32>) = parts.iter().map(|p| (p.as_ptr(), p.len() as u32)).unzip();
        let mut out = vec![0u8; self.room() + 8192];
        let mut n = out.len() as u32;
        // Un seul appel : une carte à puce ne demande son code qu'une fois.
        unsafe { CryptSignMessage(&para, true, parts.len() as u32, Some(data.as_ptr()), sizes.as_ptr(), Some(out.as_mut_ptr()), &mut n) }.map_err(|e| match code(&e) {
            0x8010_006E | 0x8007_04C7 | 0x8009_0036 => anyhow::anyhow!("cancelled"),
            // Carte retirée, clé absente du fichier ou de l'ordinateur.
            0x8009_000D | 0x8009_0016 | 0x8009_200B | 0x8010_000C | 0x8010_0069 => anyhow::anyhow!("no_key"),
            _ => anyhow::anyhow!("sign_failed: {e}"),
        })?;
        out.truncate(n as usize);
        Ok(out)
    }
}

/// Vérifie une signature détachée : le contenu est intact et signé par ce certificat (sans juger de la
/// confiance à lui accorder).
pub fn verify(cms: &[u8], parts: &[&[u8]]) -> Result<Identity> {
    let para = CRYPT_VERIFY_MESSAGE_PARA { cbSize: size_of::<CRYPT_VERIFY_MESSAGE_PARA>() as u32, dwMsgAndCertEncodingType: ENCODING.0, ..Default::default() };
    let (data, sizes): (Vec<*const u8>, Vec<u32>) = parts.iter().map(|p| (p.as_ptr(), p.len() as u32)).unzip();
    let mut who: *mut CERT_CONTEXT = std::ptr::null_mut();
    unsafe { CryptVerifyDetachedMessageSignature(&para, 0, cms, parts.len() as u32, data.as_ptr(), sizes.as_ptr(), Some(&mut who)) }.map_err(|e| anyhow::anyhow!("invalid: {e}"))?;
    if who.is_null() {
        bail!("invalid: pas de signataire");
    }
    Ok(Cert(who).identity())
}

/* ------------------------------------------------------------------ création */

/// Clé CNG, libérée (et effacée si la création échoue).
struct Key(NCRYPT_KEY_HANDLE, bool);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            if self.1 {
                let _ = NCryptDeleteKey(self.0, 0);
            } else {
                let _ = NCryptFreeObject(NCRYPT_HANDLE(self.0.0));
            }
        }
    }
}

fn subject(new: &NewIdentity) -> Result<Vec<u8>> {
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>().trim().replace('"', "\"\"");
    let name = clean(&new.name);
    if name.is_empty() || [&new.name, &new.organization, &new.email].iter().any(|s| s.chars().count() > 64) {
        bail!("bad_name");
    }
    let mut s = format!("CN=\"{name}\"");
    for (key, v) in [("O", clean(&new.organization)), ("E", clean(&new.email))] {
        if !v.is_empty() {
            s += &format!(",{key}=\"{v}\"");
        }
    }
    let s = HSTRING::from(s);
    let mut n = 0u32;
    unsafe { CertStrToNameW(X509_ASN_ENCODING, &s, CERT_X500_NAME_STR, None, None, &mut n, None) }.context("bad_name")?;
    let mut out = vec![0u8; n as usize];
    unsafe { CertStrToNameW(X509_ASN_ENCODING, &s, CERT_X500_NAME_STR, None, Some(out.as_mut_ptr()), &mut n, None) }.context("bad_name")?;
    out.truncate(n as usize);
    Ok(out)
}

/// Crée une identité auto-signée (RSA 3072, cinq ans), dans Windows ou dans un fichier .pfx.
pub fn create(new: &NewIdentity) -> Result<Identity> {
    let mut subject = subject(new)?;
    if new.file.as_ref().is_some_and(|(_, pw)| pw.chars().count() < 6) {
        bail!("short_password");
    }
    // Clé en mémoire seulement si l'identité va dans un fichier (ou pendant un test).
    let keep = new.file.is_none() && !testing();
    let container: Vec<u16> = format!("PDFReader-{:x}\0", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())).encode_utf16().collect();
    let mut provider = NCRYPT_PROV_HANDLE::default();
    let mut key = Key(NCRYPT_KEY_HANDLE::default(), false);
    unsafe {
        NCryptOpenStorageProvider(&mut provider, MS_KEY_STORAGE_PROVIDER, 0).context("fournisseur de clés")?;
        let made = NCryptCreatePersistedKey(provider, &mut key.0, NCRYPT_RSA_ALGORITHM, if keep { PCWSTR(container.as_ptr()) } else { PCWSTR::null() }, CERT_KEY_SPEC(0), NCRYPT_FLAGS(0));
        let _ = NCryptFreeObject(NCRYPT_HANDLE(provider.0));
        made.context("création de la clé")?;
        NCryptSetProperty(NCRYPT_HANDLE(key.0.0), NCRYPT_LENGTH_PROPERTY, &3072u32.to_le_bytes(), NCRYPT_FLAGS(0)).context("taille de la clé")?;
        // Exportable : l'utilisateur peut la sauvegarder ou l'emporter sur un autre ordinateur.
        let policy = NCRYPT_ALLOW_EXPORT_FLAG | NCRYPT_ALLOW_PLAINTEXT_EXPORT_FLAG;
        NCryptSetProperty(NCRYPT_HANDLE(key.0.0), NCRYPT_EXPORT_POLICY_PROPERTY, &policy.to_le_bytes(), NCRYPT_FLAGS(0)).context("export de la clé")?;
        NCryptFinalizeKey(key.0, NCRYPT_FLAGS(0)).context("création de la clé")?;
    }
    key.1 = keep;

    // Usage : signature, non-répudiation et chiffrement (recevoir des documents protégés) ; ce n'est pas une autorité.
    let (mut usage, mut basic) = ([0x03u8, 0x02, 0x04, 0xF0], [0x30u8, 0x00]);
    let ext = |oid: *const u8, critical: bool, v: &mut [u8]| CERT_EXTENSION { pszObjId: PSTR(oid as *mut u8), fCritical: BOOL::from(critical), Value: CRYPT_INTEGER_BLOB { cbData: v.len() as u32, pbData: v.as_mut_ptr() } };
    let mut list = [ext(szOID_KEY_USAGE.0, true, &mut usage), ext(c"2.5.29.19".as_ptr() as *const u8, true, &mut basic)];
    let extensions = CERT_EXTENSIONS { cExtension: list.len() as u32, rgExtension: list.as_mut_ptr() };
    let algorithm = CRYPT_ALGORITHM_IDENTIFIER { pszObjId: PSTR(szOID_RSA_SHA256RSA.0 as *mut u8), ..Default::default() };
    let blob = CRYPT_INTEGER_BLOB { cbData: subject.len() as u32, pbData: subject.as_mut_ptr() };
    let info = CRYPT_KEY_PROV_INFO { pwszContainerName: PWSTR(container.as_ptr() as *mut u16), pwszProvName: PWSTR(MS_KEY_STORAGE_PROVIDER.0 as *mut u16), ..Default::default() };
    let time = |ms: i64| {
        let [y, m, d, h, mi, s] = civil(ms).map(|v| v as u16);
        SYSTEMTIME { wYear: y, wMonth: m, wDay: d, wHour: h, wMinute: mi, wSecond: s, ..Default::default() }
    };
    // Une minute d'avance : l'horloge d'un autre ordinateur peut retarder un peu.
    let (start, end) = (time(now_ms() - 60_000), time(now_ms() + YEARS * 36_525 * DAY / 100));
    let made = unsafe {
        CertCreateSelfSignCertificate(
            Some(HCRYPTPROV_OR_NCRYPT_KEY_HANDLE(key.0.0)),
            &blob,
            if keep { CERT_CREATE_SELFSIGN_FLAGS(0) } else { CERT_CREATE_SELFSIGN_NO_KEY_INFO },
            keep.then_some(&info as *const _),
            Some(&algorithm),
            Some(&start),
            Some(&end),
            Some(&extensions),
        )
    };
    if made.is_null() {
        bail!("certificat refusé par Windows : {}", windows::core::Error::from_thread());
    }
    let cert = Cert(made);
    let id = cert.identity();
    if keep {
        let store = my_store()?;
        unsafe { CertAddCertificateContextToStore(Some(store.0), cert.0, CERT_STORE_ADD_NEW, None) }.context("ajout au magasin de Windows")?;
        key.1 = false;
        return Ok(id);
    }
    let store = match &new.file {
        Some(_) => Store(memory_store()?),
        None => my_store()?,
    };
    let mut held: *mut CERT_CONTEXT = std::ptr::null_mut();
    unsafe { CertAddCertificateContextToStore(Some(store.0), cert.0, CERT_STORE_ADD_ALWAYS, Some(&mut held)) }.context("ajout du certificat")?;
    let held = Cert(held);
    // Clé en mémoire : attachée au certificat du magasin (l'ajout ne la copie pas), qui la libère.
    let link = CERT_KEY_CONTEXT { cbSize: size_of::<CERT_KEY_CONTEXT>() as u32, Anonymous: CERT_KEY_CONTEXT_0 { hNCryptKey: key.0 }, dwKeySpec: CERT_NCRYPT_KEY_SPEC.0 };
    unsafe { CertSetCertificateContextProperty(held.0, CERT_KEY_CONTEXT_PROP_ID, 0, Some(&link as *const _ as *const c_void)) }.context("clé du certificat")?;
    std::mem::forget(key);
    if let Some((path, password)) = &new.file {
        export(&store, path, password)?;
    }
    Ok(id)
}

/// Retire de Windows une identité et sa clé (essais : l'application ne supprime rien).
#[doc(hidden)]
pub fn remove(id: &str) -> Result<()> {
    let store = my_store()?;
    let cert = certs_in(&store).into_iter().find(|c| c.has_key() && c.identity().id == id).context("not_found")?;
    let (mut key, mut spec, mut free) = (HCRYPTPROV_OR_NCRYPT_KEY_HANDLE::default(), CERT_KEY_SPEC(0), BOOL(0));
    unsafe {
        CryptAcquireCertificatePrivateKey(cert.0, CRYPT_ACQUIRE_ONLY_NCRYPT_KEY_FLAG | CRYPT_ACQUIRE_SILENT_FLAG, None, &mut key, Some(&mut spec), Some(&mut free))?;
        NCryptDeleteKey(NCRYPT_KEY_HANDLE(key.0), 0)?;
        // CertDeleteCertificateFromStore libère toujours le contexte qu'on lui donne.
        CertDeleteCertificateFromStore(CertDuplicateCertificateContext(Some(cert.0)))?;
    }
    Ok(())
}

/// Écrit les certificats de `store` et leurs clés dans un fichier protégé.
fn export(store: &Store, path: &Path, password: &str) -> Result<()> {
    let password = HSTRING::from(password);
    let mut blob = CRYPT_INTEGER_BLOB::default();
    let flags = EXPORT_PRIVATE_KEYS | REPORT_NOT_ABLE_TO_EXPORT_PRIVATE_KEY | REPORT_NO_PRIVATE_KEY;
    unsafe { PFXExportCertStoreEx(store.0, &mut blob, &password, std::ptr::null(), flags) }.context("export de l'identité")?;
    let mut out = vec![0u8; blob.cbData as usize];
    blob.pbData = out.as_mut_ptr();
    unsafe { PFXExportCertStoreEx(store.0, &mut blob, &password, std::ptr::null(), flags) }.context("export de l'identité")?;
    out.truncate(blob.cbData as usize);
    crate::atomic_write(path, |f| Ok(std::io::Write::write_all(f, &out)?))
}
