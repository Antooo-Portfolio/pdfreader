//! Phase 2, « Valider une signature » : contrôle d'une signature CMS et de l'identité du signataire.
//!
//! Tout est fait par Windows et sans réseau : la révocation d'un certificat n'est connue que si
//! Windows l'a déjà en mémoire, et l'interface le dit.

use std::ffi::c_void;

use serde::Serialize;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Security::Cryptography::*;
use windows::core::{PSTR, w};

use crate::certs::{Cert, ENCODING, Identity, Store, code, from_civil, is_mine, ms_of, now_ms};

/// Format annoncé par le document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Signature détachée des octets (PAdES, PKCS#7).
    Detached,
    /// Ancien format : la signature porte sur l'empreinte SHA-1 des octets.
    Sha1,
    /// Horodatage du document entier par une autorité.
    Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Seal {
    /// Les octets couverts sont exactement ceux qui ont été signés.
    Intact,
    /// Les octets couverts ont changé, ou la signature est fausse.
    Broken,
    /// Signature illisible.
    Damaged,
    /// Algorithme ou format que Windows ne sait pas contrôler.
    Unsupported,
}

/// Ce que vaut l'identité annoncée, d'après les autorités connues de Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    Trusted,
    /// Créée par le signataire lui-même.
    SelfSigned,
    UnknownIssuer,
    /// Le certificat n'était pas en cours de validité à la date de signature.
    OutOfDate,
    /// Révoqué, interdit, ou certificat non conforme.
    Refused,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signatory {
    pub name: String,
    pub issuer: String,
    pub from: i64,
    pub until: i64,
    /// Empreinte SHA-256 du certificat : ce que deux personnes comparent pour s'assurer de l'identité.
    pub sha256: String,
    pub trust: Trust,
    /// Expiré aujourd'hui (il pouvait être valide à la signature).
    pub expired: bool,
    /// Une des identités de l'utilisateur de cet ordinateur.
    pub mine: bool,
}

/// Date certifiée par une autorité d'horodatage.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stamp {
    pub time: i64,
    pub by: String,
    pub trusted: bool,
}

#[derive(Debug, Clone)]
pub struct Checked {
    pub seal: Seal,
    pub signer: Option<Signatory>,
    pub stamp: Option<Stamp>,
    /// Date inscrite dans la signature (horloge du signataire).
    pub signed_at: Option<i64>,
    /// Empreinte utilisée : « SHA-256 »…
    pub hash: String,
}

impl Checked {
    fn only(seal: Seal) -> Checked {
        Checked { seal, signer: None, stamp: None, signed_at: None, hash: String::new() }
    }
}

/* ------------------------------------------------------------------ lecture du message */

struct Msg(*mut c_void);

impl Drop for Msg {
    fn drop(&mut self) {
        let _ = unsafe { CryptMsgClose(Some(self.0)) };
    }
}

impl Msg {
    fn open(cms: &[u8], flags: u32) -> Option<Msg> {
        let h = unsafe { CryptMsgOpenToDecode(ENCODING.0, flags, 0, None, None, None) };
        if h.is_null() {
            return None;
        }
        let m = Msg(h);
        unsafe { CryptMsgUpdate(m.0, Some(cms), true) }.ok()?;
        Some(m)
    }
    /// Paramètre brut, aligné pour y lire les structures de Windows.
    fn param(&self, kind: u32) -> Option<Vec<u64>> {
        let mut n = 0u32;
        unsafe { CryptMsgGetParam(self.0, kind, 0, None, &mut n) }.ok()?;
        let mut v = vec![0u64; (n as usize).div_ceil(8).max(1)];
        unsafe { CryptMsgGetParam(self.0, kind, 0, Some(v.as_mut_ptr() as *mut c_void), &mut n) }.ok()?;
        Some(v)
    }
}

fn blob(b: &CRYPT_INTEGER_BLOB) -> &[u8] {
    if b.cbData == 0 || b.pbData.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(b.pbData, b.cbData as usize) } }
}

fn oid(p: PSTR) -> String {
    if p.is_null() { String::new() } else { unsafe { p.to_string() }.unwrap_or_default() }
}

/// Première valeur d'un attribut.
fn attribute(list: &CRYPT_ATTRIBUTES, id: &str) -> Option<Vec<u8>> {
    if list.cAttr == 0 || list.rgAttr.is_null() {
        return None;
    }
    let all = unsafe { std::slice::from_raw_parts(list.rgAttr, list.cAttr as usize) };
    let a = all.iter().find(|a| oid(a.pszObjId) == id)?;
    if a.cValue == 0 || a.rgValue.is_null() { None } else { Some(blob(unsafe { &*a.rgValue }).to_vec()) }
}

/// Date DER : « AAMMJJhhmmssZ » ou « AAAAMMJJhhmmssZ ».
fn der_time(v: &[u8]) -> Option<i64> {
    let (tag, body) = (*v.first()?, v.get(2..)?);
    let (year, rest) = match tag {
        0x17 => {
            let y: i64 = std::str::from_utf8(body.get(..2)?).ok()?.parse().ok()?;
            (if y < 50 { 2000 + y } else { 1900 + y }, body.get(2..)?)
        }
        0x18 => (std::str::from_utf8(body.get(..4)?).ok()?.parse().ok()?, body.get(4..)?),
        _ => return None,
    };
    let n = |i: usize| rest.get(i * 2..i * 2 + 2).and_then(|b| std::str::from_utf8(b).ok()).and_then(|s| s.parse::<i64>().ok());
    from_civil([year, n(0)?, n(1)?, n(2)?, n(3)?, n(4).unwrap_or(0)])
}

fn hash_name(oid: &str) -> &str {
    match oid {
        "1.3.14.3.2.26" => "SHA-1",
        "1.2.840.113549.2.5" => "MD5",
        "2.16.840.1.101.3.4.2.1" => "SHA-256",
        "2.16.840.1.101.3.4.2.2" => "SHA-384",
        "2.16.840.1.101.3.4.2.3" => "SHA-512",
        other => other,
    }
}

/// Empreinte calculée par Windows.
fn digest(algorithm: windows::core::PCWSTR, data: &[u8]) -> Option<Vec<u8>> {
    let mut out = [0u8; 64];
    let mut n = out.len() as u32;
    unsafe { CryptHashCertificate2(algorithm, 0, None, Some(data), Some(out.as_mut_ptr()), &mut n) }.ok()?;
    Some(out[..n as usize].to_vec())
}

/* ------------------------------------------------------------------ confiance */

/// Jusqu'à quelle autorité remonte ce certificat, à cette date.
fn judge(cert: &Cert, extra: Option<HCERTSTORE>, at: i64, usage: Option<PSTR>) -> Trust {
    let mut wanted = usage.unwrap_or(PSTR::null());
    let mut para = CERT_CHAIN_PARA { cbSize: size_of::<CERT_CHAIN_PARA>() as u32, ..Default::default() };
    if usage.is_some() {
        para.RequestedUsage.Usage = CTL_USAGE { cUsageIdentifier: 1, rgpszUsageIdentifier: &mut wanted };
    }
    let ticks = ((at + 11_644_473_600_000).max(0) * 10_000) as u64;
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    // Aucune connexion : ni liste de révocation, ni autorité à télécharger.
    let flags = CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL | CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE | CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY;
    let mut ctx: *mut CERT_CHAIN_CONTEXT = std::ptr::null_mut();
    if unsafe { CertGetCertificateChain(None, cert.0, Some(&time), extra, &para, flags, None, &mut ctx) }.is_err() || ctx.is_null() {
        return Trust::Refused;
    }
    let status = unsafe { (*ctx).TrustStatus.dwErrorStatus };
    unsafe { CertFreeCertificateChain(ctx) };
    let status = status & !(CERT_TRUST_REVOCATION_STATUS_UNKNOWN | CERT_TRUST_IS_OFFLINE_REVOCATION);
    let id = cert.identity();
    let unknown = CERT_TRUST_IS_UNTRUSTED_ROOT | CERT_TRUST_IS_PARTIAL_CHAIN;
    let dates = CERT_TRUST_IS_NOT_TIME_VALID | CERT_TRUST_IS_NOT_TIME_NESTED;
    if status & !(unknown | dates) != 0 || id.problem == Some("usage") {
        Trust::Refused
    } else if status & unknown != 0 {
        if id.self_signed { Trust::SelfSigned } else { Trust::UnknownIssuer }
    } else if status & dates != 0 {
        Trust::OutOfDate
    } else {
        Trust::Trusted
    }
}

fn signatory(cert: &Cert, extra: Option<HCERTSTORE>, at: i64, usage: Option<PSTR>) -> Signatory {
    use sha2::{Digest, Sha256};
    let Identity { id, name, issuer, from, until, .. } = cert.identity();
    Signatory {
        trust: judge(cert, extra, at, usage),
        expired: until < now_ms(),
        mine: is_mine(&id),
        sha256: Sha256::digest(cert.der()).iter().map(|b| format!("{b:02x}")).collect(),
        name,
        issuer,
        from,
        until,
    }
}

/* ------------------------------------------------------------------ contrôle */

fn seal_of(e: &windows::core::Error) -> Seal {
    match code(e) {
        // Empreinte différente, signature fausse, aucun signataire.
        0x8009_1007 | 0x8009_0002 | 0x8009_0006 | 0x8009_200E | 0xC000_A000 => Seal::Broken,
        0x8009_1002 | 0x8009_0008 | 0x8009_0029 => Seal::Unsupported,
        _ => Seal::Damaged,
    }
}

const STAMP_USAGE: PSTR = PSTR(c"1.3.6.1.5.5.7.3.8".as_ptr() as *mut u8);

/// Horodatage : date et autorité, si le jeton porte bien sur `data`.
fn stamp(token: &[u8], data: &[u8]) -> Result<(Stamp, Signatory), Seal> {
    let mut ctx: *mut CRYPT_TIMESTAMP_CONTEXT = std::ptr::null_mut();
    let mut who: *mut CERT_CONTEXT = std::ptr::null_mut();
    let mut store = HCERTSTORE::default();
    unsafe { CryptVerifyTimeStampSignature(token, Some(data), None, &mut ctx, &mut who, Some(&mut store)) }.map_err(|e| seal_of(&e))?;
    let store = (!store.is_invalid()).then(|| Store(store));
    let cert = (!who.is_null()).then(|| Cert(who));
    let time = if ctx.is_null() {
        None
    } else {
        let info = unsafe { (*ctx).pTimeStamp };
        // Windows ne garantit pas l'alignement de cette structure.
        let t = (!info.is_null()).then(|| ms_of(unsafe { std::ptr::addr_of!((*info).ftTime).read_unaligned() }));
        unsafe { CryptMemFree(Some(ctx as *const c_void)) };
        t
    };
    let (Some(cert), Some(time)) = (cert, time) else { return Err(Seal::Damaged) };
    let by = signatory(&cert, store.as_ref().map(|s| s.0), time, Some(STAMP_USAGE));
    Ok((Stamp { time, by: by.name.clone(), trusted: by.trust == Trust::Trusted }, by))
}

/// Contrôle `cms` sur les octets de `parts` mis bout à bout. `claimed` : date annoncée par le document.
pub fn check(format: Format, cms: &[u8], parts: &[&[u8]], claimed: Option<i64>) -> Checked {
    let now = now_ms();
    if format == Format::Timestamp {
        return match stamp(cms, &parts.concat()) {
            Ok((stamp, by)) => Checked { signer: Some(by), stamp: Some(stamp), ..Checked::only(Seal::Intact) },
            Err(seal) => Checked::only(seal),
        };
    }
    let Some(msg) = Msg::open(cms, if format == Format::Detached { CMSG_DETACHED_FLAG } else { 0 }) else { return Checked::only(Seal::Damaged) };
    // Un document PDF porte un seul signataire par signature.
    if msg.param(CMSG_SIGNER_COUNT_PARAM).is_none_or(|n| n[0] as u32 != 1) {
        return Checked::only(Seal::Damaged);
    }
    let Some(raw) = msg.param(CMSG_SIGNER_INFO_PARAM) else { return Checked::only(Seal::Damaged) };
    let info = unsafe { &*(raw.as_ptr() as *const CMSG_SIGNER_INFO) };
    let mut out = Checked { hash: hash_name(&oid(info.HashAlgorithm.pszObjId)).to_string(), ..Checked::only(Seal::Damaged) };
    out.signed_at = attribute(&info.AuthAttrs, "1.2.840.113549.1.9.5").and_then(|v| der_time(&v));

    let para = CRYPT_VERIFY_MESSAGE_PARA { cbSize: size_of::<CRYPT_VERIFY_MESSAGE_PARA>() as u32, dwMsgAndCertEncodingType: ENCODING.0, ..Default::default() };
    let mut who: *mut CERT_CONTEXT = std::ptr::null_mut();
    let done = if format == Format::Detached {
        let (data, sizes): (Vec<*const u8>, Vec<u32>) = parts.iter().map(|p| (p.as_ptr(), p.len() as u32)).unzip();
        unsafe { CryptVerifyDetachedMessageSignature(&para, 0, cms, parts.len() as u32, data.as_ptr(), sizes.as_ptr(), Some(&mut who)) }.map(|_| true)
    } else {
        let mut content = vec![0u8; cms.len()];
        let mut n = content.len() as u32;
        unsafe { CryptVerifyMessageSignature(&para, 0, cms, Some(content.as_mut_ptr()), Some(&mut n), Some(&mut who)) }.map(|_| digest(w!("SHA1"), &parts.concat()).is_some_and(|h| h == content[..n as usize]))
    };
    let cert = (!who.is_null()).then(|| Cert(who));
    out.seal = match done {
        Ok(true) => Seal::Intact,
        Ok(false) => Seal::Broken,
        Err(e) => seal_of(&e),
    };
    let Some(cert) = cert else {
        if out.seal == Seal::Intact {
            out.seal = Seal::Damaged;
        }
        return out;
    };
    // Le certificat montré doit être celui que la signature désigne (CAdES).
    for id in ["1.2.840.113549.1.9.16.2.47", "1.2.840.113549.1.9.16.2.12"] {
        if let Some(v) = attribute(&info.AuthAttrs, id) {
            let named = [w!("SHA1"), w!("SHA256"), w!("SHA384"), w!("SHA512")].into_iter().filter_map(|a| digest(a, cert.der())).any(|h| v.windows(h.len()).any(|x| x == h));
            if !named {
                out.seal = Seal::Broken;
            }
        }
    }
    if out.seal != Seal::Intact {
        return out;
    }
    if let Some(token) = attribute(&info.UnauthAttrs, "1.2.840.113549.1.9.16.2.14") {
        out.stamp = stamp(&token, blob(&info.EncryptedHash)).ok().map(|s| s.0);
    }
    // Valide à la date certifiée ; à défaut, à la date annoncée, jamais dans l'avenir.
    let at = out.stamp.as_ref().filter(|s| s.trusted).map(|s| s.time).or(out.signed_at).or(claimed).unwrap_or(now).min(now);
    let store = unsafe { CryptGetMessageCertificates(ENCODING.0, None, 0, cms) }.ok().map(Store);
    out.signer = Some(signatory(&cert, store.as_ref().map(|s| s.0), at, None));
    out
}

/// Combien d'autorités de Windows sont reconnues (essais : `judge` sait dire oui).
#[doc(hidden)]
pub fn trusted_roots() -> usize {
    let Ok(store) = unsafe { CertOpenSystemStoreW(None, w!("ROOT")) }.map(Store) else { return 0 };
    let known = |c: &Cert| {
        let i = c.identity();
        i.problem.is_none() && judge(c, None, now_ms(), None) == Trust::Trusted
    };
    crate::certs::certs_in(&store).iter().filter(|c| known(c)).count()
}
