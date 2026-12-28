//! Phase 2, « Horodater une signature » : un service extérieur atteste la date et l'heure (RFC 3161, PAdES niveau T).
//!
//! C'est le seul envoi sur Internet du moteur, et seulement quand l'utilisateur le demande pour cette signature. Le service
//! reçoit une empreinte de la signature : ni le document, ni le nom du signataire.

use std::ffi::c_void;

use anyhow::{Context, Result, bail};
use windows::Win32::Security::Cryptography::*;
use windows::core::{BOOL, HSTRING, PCSTR, PSTR};

use crate::certs::ENCODING;

/// Temps laissé au service pour répondre (ms).
const TIMEOUT: u32 = 20_000;
/// Place d'un jeton dans la signature, certificats du service compris : 6 à 7 Ko en pratique.
pub const ROOM: usize = 24_576;
/// Attribut non signé qui porte le jeton.
const TOKEN: PCSTR = PCSTR(c"1.2.840.113549.1.9.16.2.14".as_ptr() as *const u8);

struct Msg(*mut c_void);

impl Drop for Msg {
    fn drop(&mut self) {
        let _ = unsafe { CryptMsgClose(Some(self.0)) };
    }
}

impl Msg {
    fn param(&self, what: u32) -> Result<Vec<u8>> {
        let mut n = 0u32;
        unsafe { CryptMsgGetParam(self.0, what, 0, None, &mut n) }.context("lecture de la signature")?;
        let mut out = vec![0u8; n as usize];
        unsafe { CryptMsgGetParam(self.0, what, 0, Some(out.as_mut_ptr() as *mut c_void), &mut n) }.context("lecture de la signature")?;
        out.truncate(n as usize);
        Ok(out)
    }
}

/// Adresse utilisable : http ou https (le jeton est signé, il n'a pas besoin d'un canal chiffré).
fn valid(url: &str) -> bool {
    let host = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    host.is_some_and(|h| !h.is_empty() && !h.starts_with('/')) && url.len() <= 500 && url.chars().all(|c| c.is_ascii_graphic())
}

/// Jeton du service `url` pour `data`, vérifié. Erreurs : « timestamp_address », « timestamp_failed ».
fn token(url: &str, data: &[u8]) -> Result<Vec<u8>> {
    if !valid(url) {
        bail!("timestamp_address");
    }
    // Nombre au hasard rendu par le service : la réponse est bien celle de cette demande.
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("aléa indisponible : {e}"))?;
    nonce[7] = nonce[7] & 0x7F | 1;
    let para = CRYPT_TIMESTAMP_PARA { fRequestCerts: BOOL(1), Nonce: CRYPT_INTEGER_BLOB { cbData: 8, pbData: nonce.as_mut_ptr() }, ..Default::default() };
    let mut ctx: *mut CRYPT_TIMESTAMP_CONTEXT = std::ptr::null_mut();
    let mut who: *mut CERT_CONTEXT = std::ptr::null_mut();
    let flags = TIMESTAMP_VERIFY_CONTEXT_SIGNATURE | TIMESTAMP_NO_AUTH_RETRIEVAL;
    unsafe { CryptRetrieveTimeStamp(&HSTRING::from(url), flags, TIMEOUT, szOID_NIST_sha256, Some(&para), data, &mut ctx, &mut who, None) }.map_err(|e| anyhow::anyhow!("timestamp_failed: {e}"))?;
    if !who.is_null() {
        let _ = unsafe { CertFreeCertificateContext(Some(who)) };
    }
    if ctx.is_null() {
        bail!("timestamp_failed");
    }
    let out = unsafe { std::slice::from_raw_parts((*ctx).pbEncoded, (*ctx).cbEncoded as usize) }.to_vec();
    unsafe { CryptMemFree(Some(ctx as *const c_void)) };
    Ok(out)
}

/// Ajoute à une signature CMS détachée la date attestée par le service `url`.
pub fn add(cms: &[u8], url: &str) -> Result<Vec<u8>> {
    let h = unsafe { CryptMsgOpenToDecode(ENCODING.0, CMSG_DETACHED_FLAG, 0, None, None, None) };
    if h.is_null() {
        bail!("lecture de la signature");
    }
    let msg = Msg(h);
    unsafe { CryptMsgUpdate(msg.0, Some(cms), true) }.context("lecture de la signature")?;
    let mut token = token(url, &msg.param(CMSG_ENCRYPTED_DIGEST)?)?;

    let mut value = CRYPT_INTEGER_BLOB { cbData: token.len() as u32, pbData: token.as_mut_ptr() };
    let attribute = CRYPT_ATTRIBUTE { pszObjId: PSTR(TOKEN.0 as *mut u8), cValue: 1, rgValue: &mut value };
    let encode = |out: Option<*mut c_void>, n: &mut u32| unsafe { CryptEncodeObjectEx(ENCODING, PKCS_ATTRIBUTE, &attribute as *const _ as *const c_void, CRYPT_ENCODE_OBJECT_FLAGS(0), None, out, n) };
    let mut n = 0u32;
    encode(None, &mut n).context("horodatage")?;
    let mut encoded = vec![0u8; n as usize];
    encode(Some(encoded.as_mut_ptr() as *mut c_void), &mut n).context("horodatage")?;
    let para = CMSG_CTRL_ADD_SIGNER_UNAUTH_ATTR_PARA { cbSize: size_of::<CMSG_CTRL_ADD_SIGNER_UNAUTH_ATTR_PARA>() as u32, dwSignerIndex: 0, blob: CRYPT_INTEGER_BLOB { cbData: n, pbData: encoded.as_mut_ptr() } };
    unsafe { CryptMsgControl(msg.0, 0, CMSG_CTRL_ADD_SIGNER_UNAUTH_ATTR, Some(&para as *const _ as *const c_void)) }.context("horodatage")?;
    msg.param(CMSG_ENCODED_MESSAGE)
}
