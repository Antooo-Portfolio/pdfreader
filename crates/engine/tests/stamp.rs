//! Phase 2, « Horodater une signature » : date attestée ajoutée à la signature, réponses refusées, service absent. Le
//! service est joué par le test, sur cet ordinateur : rien ne part sur Internet.
#![cfg(windows)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use lopdf::Document;
use pdfreader_engine::signatures::{Verdict, check};
use pdfreader_engine::{certs, sign, stamp};

use crate::common::pdfium;
use crate::sign::{blank, frame, identity, lines, request};

fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut out = vec![tag];
    match body.len() {
        n @ 0..=127 => out.push(n as u8),
        n @ 128..=255 => out.extend([0x81, n as u8]),
        n => out.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend(body);
    out
}

/// Étiquette et contenu du premier élément, puis tous ceux de ce contenu, entiers.
fn inside(b: &[u8]) -> Vec<&[u8]> {
    fn head(b: &[u8]) -> (usize, usize) {
        match b[1] {
            n @ 0..=0x7F => (2, n as usize),
            0x81 => (3, b[2] as usize),
            _ => (4, (b[2] as usize) << 8 | b[3] as usize),
        }
    }
    let (at, len) = head(b);
    let mut rest = &b[at..at + len];
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (at, len) = head(rest);
        out.push(&rest[..at + len]);
        rest = &rest[at + len..];
    }
    out
}

/// Réponse d'un service pour cette empreinte, signée par l'identité d'essai.
fn answer(hash: &[u8], nonce: &[u8]) -> Vec<u8> {
    let sha256 = der(0x30, &[&[0x06, 9, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01], &[0x05, 0x00]]);
    let info = der(0x30, &[&[0x02, 1, 1], &[0x06, 3, 0x2A, 0x03, 0x04], &der(0x30, &[&sha256, &der(0x04, &[hash])]), &[0x02, 1, 7], &der(0x18, &[b"20261224083000Z"]), nonce]);
    let cms = certs::open(&identity().1).unwrap().sign(&[&info]).unwrap();
    // Le contenu signé rejoint le message, avec le type d'un horodatage.
    let content = der(0x30, &[&[0x06, 11, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x04], &der(0xA0, &[&der(0x04, &[&info])])]);
    let outer = inside(&cms);
    let wrapped = inside(outer[1])[0];
    let mut fields = inside(wrapped);
    // Version 3 : contenu autre que des données ordinaires.
    fields[0] = &[0x02, 1, 3];
    fields[2] = &content;
    let token = der(0x30, &[outer[0], &der(0xA0, &[&der(0x30, &fields)])]);
    der(0x30, &[&der(0x30, &[&[0x02, 1, 0]]), &token])
}

/// Service local ; `spoil` change la réponse. Rend son adresse et les demandes reçues.
fn service(spoil: impl Fn(&[u8], &[u8]) -> Vec<u8> + Send + 'static) -> (String, mpsc::Receiver<Vec<u8>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tsr", l.local_addr().unwrap());
    let (tell, heard) = mpsc::channel();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            let body = loop {
                let n = s.read(&mut buf).unwrap();
                got.extend(&buf[..n]);
                let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                let text = String::from_utf8_lossy(&got[..at]).to_ascii_lowercase();
                let len: usize = text.lines().find_map(|l| l.strip_prefix("content-length:")).unwrap().trim().parse().unwrap();
                if text.contains("100-continue") && got.len() == at + 4 {
                    s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
                }
                if got.len() >= at + 4 + len {
                    break got[at + 4..].to_vec();
                }
            };
            let at = body.windows(2).position(|w| w == [0x04, 0x20]).unwrap() + 2;
            let nonce = &body[at + 32..at + 34 + body[at + 33] as usize];
            let r = spoil(&body[at..at + 32], nonce);
            s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/timestamp-reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", r.len()).as_bytes()).unwrap();
            s.write_all(&r).unwrap();
            let _ = tell.send(body);
        }
    });
    (url, heard)
}

fn signed(url: &str) -> Result<Vec<u8>, String> {
    let base = blank(0, false, true);
    let l = lines();
    let signer = certs::open(&identity().1).unwrap();
    sign::sign(&base, &request(frame(&pdfium(), &base), None, &l), signer.room() + stamp::ROOM, &|parts| stamp::add(&signer.sign(parts)?, url)).map_err(|e| e.to_string())
}

#[test]
fn trusted_time_is_added() {
    let (url, heard) = service(answer);
    let out = signed(&url).unwrap();
    if let Ok(dir) = std::env::var("PDFREADER_STAMP_OUT") {
        std::fs::write(std::path::Path::new(&dir).join("horodate.pdf"), &out).unwrap();
    }
    // Une seule demande, sans rien du document ni du signataire.
    let sent = heard.recv().unwrap();
    assert!(sent.len() < 100 && heard.try_recv().is_err(), "{} octets", sent.len());
    let pages = Document::load_mem(&out).unwrap().page_iter().count();
    let r = check(&out, None, pages).unwrap().remove(0);
    assert_eq!(r.verdict, Verdict::Valid);
    let s = r.stamp.expect("horodatage");
    assert_eq!(certs::civil(s.time), [2026, 12, 24, 8, 30, 0]);
    // Une identité d'essai n'est pas une autorité d'horodatage.
    assert!(!s.trusted);
}

#[test]
fn bad_answers_are_refused() {
    // Autre empreinte, autre demande, refus du service, page web à la place.
    let other = [7u8; 32];
    let failed = |url: &str| signed(url).unwrap_err();
    assert!(failed(&service(move |_, n| answer(&other, n)).0).contains("timestamp_failed"));
    assert!(failed(&service(|h, _| answer(h, &[0x02, 1, 9])).0).contains("timestamp_failed"));
    assert!(failed(&service(|_, _| der(0x30, &[&der(0x30, &[&[0x02, 1, 2]])])).0).contains("timestamp_failed"));
    assert!(failed(&service(|_, _| b"<html></html>".to_vec()).0).contains("timestamp_failed"));
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    assert!(failed(&format!("http://{free}/")).contains("timestamp_failed"));
    for url in ["", "http://", "file:///C:/x", "ftp://a/b", "http://a b/"] {
        assert_eq!(failed(url), "timestamp_address", "{url}");
    }
}

/// Avec un vrai service (`PDFREADER_TSA` : son adresse) : il reçoit l'empreinte d'une signature d'essai.
#[test]
#[ignore = "demande Internet"]
fn real_service() {
    let url = std::env::var("PDFREADER_TSA").unwrap();
    let out = signed(&url).unwrap();
    if let Ok(dir) = std::env::var("PDFREADER_STAMP_OUT") {
        std::fs::write(std::path::Path::new(&dir).join("horodate-vrai.pdf"), &out).unwrap();
    }
    let r = check(&out, None, 1).unwrap().remove(0);
    let s = r.stamp.unwrap();
    println!("{:?} {} {:?}", certs::civil(s.time), s.by, s.trusted);
    assert_eq!(r.verdict, Verdict::Valid);
}
