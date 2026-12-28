//! Phase 2, « Compresser » : réduit la taille d'un PDF.
//! - Images : celles qui dépassent la résolution choisie, là où elles sont posées le plus grand (à la
//!   taille de la plus grande page si on ne sait pas mesurer), sont réduites et réencodées en JPEG ; un JPEG déjà à la bonne taille n'est réencodé que si le gain
//!   est net. Images laissées telles quelles : masques, couleurs indexées ou CMJN, filtres
//!   particuliers (JBIG2, CCITT, JPEG 2000), plages /Decode, masques de couleur.
//! - Doublons (sans perte) : images, polices et profils de couleur identiques gardés une seule fois.
//! - Au choix : images en niveaux de gris, vignettes et données privées, balises, pièces jointes.
//! - Structure (sans perte) : flux compressés, objets inutiles retirés, objets regroupés en flux
//!   d'objets avec une table des références compacte.

use std::collections::HashMap;

use anyhow::{Context, Result};
use image::{DynamicImage, GrayImage, RgbImage};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::audit::{dict_of, is_image, name, placements};

/// Réglage des images ; absent : seule la structure est optimisée (sans perte).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageTarget {
    /// Résolution maximale (points par pouce) là où l'image est posée.
    pub dpi: f32,
    /// Qualité JPEG (1 à 100).
    pub quality: u8,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CompressOptions {
    pub images: Option<ImageTarget>,
    /// Photos en niveaux de gris.
    pub gray: bool,
    /// Retirer les vignettes et les données privées d'autres logiciels.
    pub private: bool,
    /// Retirer les balises d'accessibilité.
    pub tags: bool,
    /// Retirer les pièces jointes.
    pub attachments: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressReport {
    pub before: u64,
    pub after: u64,
    pub images: u32,
    pub images_recompressed: u32,
    /// Objets identiques à un autre, retirés.
    pub duplicates: u32,
}

/// Images de plus de 60 millions de pixels : laissées telles quelles (mémoire).
const MAX_PIXELS: u64 = 60_000_000;

fn int(d: &Dictionary, key: &[u8]) -> Option<i64> {
    d.get(key).ok().and_then(|o| o.as_i64().ok())
}

/// Nombre de composantes de l'espace de couleur, s'il s'agit de gris ou de RVB.
fn components(doc: &Document, cs: &Object) -> Option<u8> {
    let cs = match cs {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        o => o,
    };
    match cs {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" | b"G" => Some(1),
            b"DeviceRGB" | b"CalRGB" | b"RGB" => Some(3),
            _ => None,
        },
        Object::Array(a) => match a.first()?.as_name().ok()? {
            b"ICCBased" => {
                let id = a.get(1)?.as_reference().ok()?;
                let n = doc.get_object(id).ok()?.as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok()?;
                matches!(n, 1 | 3).then_some(n as u8)
            }
            b"CalGray" => Some(1),
            b"CalRGB" => Some(3),
            _ => None,
        },
        _ => None,
    }
}

/// Image d'un flux, si on sait la réécrire sans changer son apparence (hors perte JPEG).
fn decode(doc: &Document, s: &Stream) -> Option<(DynamicImage, bool)> {
    let d = &s.dict;
    if name(d, b"Subtype") != Some(b"Image") {
        return None;
    }
    if d.get(b"ImageMask").ok().and_then(|o| o.as_bool().ok()) == Some(true) || d.has(b"Decode") || matches!(d.get(b"Mask"), Ok(Object::Array(_))) {
        return None;
    }
    if int(d, b"BitsPerComponent") != Some(8) {
        return None;
    }
    let n = components(doc, d.get(b"ColorSpace").ok()?)?;
    let (w, h) = (int(d, b"Width")? as u64, int(d, b"Height")? as u64);
    if w == 0 || h == 0 || w * h > MAX_PIXELS {
        return None;
    }
    let filters: Vec<&[u8]> = match d.get(b"Filter") {
        Err(_) => vec![],
        Ok(Object::Name(f)) => vec![f.as_slice()],
        Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_name().ok()).collect(),
        _ => return None,
    };
    match filters.as_slice() {
        [b"DCTDecode"] => {
            let img = image::load_from_memory_with_format(&s.content, image::ImageFormat::Jpeg).ok()?;
            let ok = match n {
                1 => img.color().channel_count() == 1,
                _ => img.color().channel_count() == 3,
            };
            (ok && img.width() as u64 == w && img.height() as u64 == h).then_some((img, true))
        }
        [] | [b"FlateDecode"] => {
            let len = (w * h * n as u64) as usize;
            let raw = s.decompressed_content_with_limit(len + 16).ok()?;
            if raw.len() < len {
                return None;
            }
            let raw = raw[..len].to_vec();
            let img = if n == 1 { DynamicImage::ImageLuma8(GrayImage::from_raw(w as u32, h as u32, raw)?) } else { DynamicImage::ImageRgb8(RgbImage::from_raw(w as u32, h as u32, raw)?) };
            Some((img, false))
        }
        _ => None,
    }
}

fn jpeg(img: &DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    match img {
        DynamicImage::ImageLuma8(g) => enc.encode(g, g.width(), g.height(), image::ExtendedColorType::L8).ok()?,
        other => {
            let rgb = other.to_rgb8();
            enc.encode(&rgb, rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8).ok()?
        }
    }
    Some(out)
}

/// Réécrit une image si c'est utile : réduite de `scale` (jamais agrandie), en JPEG, en gris au besoin.
fn recompress(doc: &Document, s: &Stream, scale: f64, quality: u8, gray: bool) -> Option<Stream> {
    let (img, was_jpeg) = decode(doc, s)?;
    // Presque à la bonne taille : la réduire la rendrait floue pour rien.
    let scale = if scale > 0.95 { 1.0 } else { scale };
    // Couleur de fond donnée avec le masque : elle a trois composantes, comme l'image ; la couleur est gardée.
    let matte = s.dict.get(b"SMask").ok().and_then(|o| dict_of(doc, o)).is_some_and(|m| m.has(b"Matte"));
    let recolor = gray && !matte && img.color().channel_count() == 3;
    let img = if recolor { DynamicImage::ImageLuma8(img.to_luma8()) } else { img };
    // Image sans perte à la bonne taille (souvent du texte ou un schéma) : elle le reste.
    if scale >= 1.0 && !was_jpeg {
        if !recolor {
            return None;
        }
        let mut dict = s.dict.clone();
        for key in [&b"Filter"[..], b"DecodeParms", b"Length"] {
            dict.remove(key);
        }
        dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        let mut out = Stream::new(dict, img.into_bytes());
        out.compress().ok()?;
        return Some(out);
    }
    let img = if scale < 1.0 {
        let (w, h) = (((img.width() as f64 * scale).round() as u32).max(1), ((img.height() as f64 * scale).round() as u32).max(1));
        img.resize_exact(w, h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let data = jpeg(&img, quality)?;
    // Un JPEG laissé à sa taille n'est remplacé que pour un gain net (30 %), le reste pour 5 %.
    let limit = if recolor { usize::MAX } else if scale >= 1.0 { s.content.len() * 7 / 10 } else { s.content.len() * 95 / 100 };
    if data.len() >= limit {
        return None;
    }
    let mut dict = s.dict.clone();
    dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
    dict.remove(b"DecodeParms");
    dict.set("Width", img.width() as i64);
    dict.set("Height", img.height() as i64);
    dict.set("BitsPerComponent", 8);
    if recolor {
        dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
    }
    let mut out = Stream::new(dict, data);
    out.allows_compression = false;
    Some(out)
}

/// Objets qu'on peut partager sans risque : images, polices, tables de caractères, profils de couleur.
/// Le reste (pages, commentaires, contenus) peut être modifié à un endroit et pas à l'autre.
fn sharable(doc: &Document) -> Vec<ObjectId> {
    let mut ids = Vec::new();
    for (id, o) in &doc.objects {
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            Object::Array(a) if a.first().and_then(|x| x.as_name().ok()) == Some(b"ICCBased") => {
                ids.push(*id);
                continue;
            }
            _ => continue,
        };
        if is_image(o) || matches!(name(d, b"Type"), Some(b"Font" | b"FontDescriptor" | b"CMap")) {
            ids.push(*id);
        }
        for key in [&b"FontFile"[..], b"FontFile2", b"FontFile3", b"ToUnicode", b"CIDToGIDMap", b"CIDSet", b"DestOutputProfile"] {
            ids.extend(d.get(key).ok().and_then(|x| x.as_reference().ok()));
        }
    }
    let mut icc = |a: &[Object]| {
        if a.first().and_then(|x| x.as_name().ok()) == Some(b"ICCBased") {
            ids.extend(a.get(1).and_then(|x| x.as_reference().ok()));
        }
    };
    for o in doc.objects.values() {
        match o {
            Object::Array(a) => icc(a),
            Object::Stream(s) => {
                if let Ok(Object::Array(a)) = s.dict.get(b"ColorSpace") {
                    icc(a);
                }
            }
            _ => {}
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Écriture sans ambiguïté d'un objet, pour comparer : clés triées, longueurs devant les chaînes.
fn canonical(o: &Object, out: &mut Vec<u8>) {
    let text = |tag: u8, s: &[u8], out: &mut Vec<u8>| {
        out.push(tag);
        out.extend((s.len() as u64).to_le_bytes());
        out.extend(s);
    };
    let dict = |d: &Dictionary, out: &mut Vec<u8>| {
        let mut entries: Vec<_> = d.iter().filter(|(k, _)| k.as_slice() != b"Length").collect();
        entries.sort_by_key(|(k, _)| *k);
        out.push(b'<');
        out.extend((entries.len() as u64).to_le_bytes());
        for (k, v) in entries {
            text(b'k', k, out);
            canonical(v, out);
        }
    };
    match o {
        Object::Null => out.push(b'0'),
        Object::Boolean(b) => out.extend([b'b', *b as u8]),
        Object::Integer(i) => {
            out.push(b'i');
            out.extend(i.to_le_bytes());
        }
        Object::Real(r) => {
            out.push(b'r');
            out.extend(r.to_bits().to_le_bytes());
        }
        Object::Name(n) => text(b'n', n, out),
        Object::String(s, _) => text(b's', s, out),
        Object::Array(a) => {
            out.push(b'[');
            out.extend((a.len() as u64).to_le_bytes());
            a.iter().for_each(|x| canonical(x, out));
        }
        Object::Dictionary(d) => dict(d, out),
        Object::Stream(s) => {
            dict(&s.dict, out);
            text(b'c', &s.content, out);
        }
        Object::Reference(id) => {
            out.push(b'R');
            out.extend(id.0.to_le_bytes());
            out.extend(id.1.to_le_bytes());
        }
    }
}

fn redirect(o: &mut Object, to: &HashMap<ObjectId, ObjectId>) {
    match o {
        Object::Reference(id) => {
            if let Some(n) = to.get(id) {
                *id = *n;
            }
        }
        Object::Array(a) => a.iter_mut().for_each(|x| redirect(x, to)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, v)| redirect(v, to)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, v)| redirect(v, to)),
        _ => {}
    }
}

/// Garde un seul exemplaire des objets identiques. Un tour réunit les fichiers de police, le suivant les
/// polices qui les désignent, et ainsi de suite.
fn merge_duplicates(doc: &mut Document) -> u32 {
    let mut merged = 0;
    for _ in 0..8 {
        let mut seen: HashMap<[u8; 32], ObjectId> = HashMap::new();
        let mut to = HashMap::new();
        for id in sharable(doc) {
            let Some(o) = doc.objects.get(&id) else { continue };
            let mut bytes = Vec::new();
            canonical(o, &mut bytes);
            let first = *seen.entry(Sha256::digest(&bytes).into()).or_insert(id);
            if first != id {
                to.insert(id, first);
            }
        }
        if to.is_empty() {
            break;
        }
        merged += to.len() as u32;
        for id in to.keys() {
            doc.objects.remove(id);
        }
        doc.objects.values_mut().for_each(|o| redirect(o, &to));
    }
    merged
}

/// Retire des clés de tous les dictionnaires du document.
fn strip(doc: &mut Document, keys: &[&[u8]]) {
    for o in doc.objects.values_mut() {
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &mut s.dict,
            _ => continue,
        };
        for key in keys {
            d.remove(key);
        }
    }
}

/// Compresse un PDF en clair (`longest_page` : plus grand côté de page, en points).
pub fn compress(plain: &[u8], opts: &CompressOptions, longest_page: f32) -> Result<(Vec<u8>, CompressReport)> {
    let without;
    let source = if opts.attachments {
        without = crate::clean::clean(plain, &crate::clean::CleanOptions { attachments: true, ..Default::default() })?.0;
        &without
    } else {
        plain
    };
    let mut doc = Document::load_mem(source).context("lecture du document")?;
    if doc.is_encrypted() {
        anyhow::bail!("encrypted");
    }
    if opts.private {
        strip(&mut doc, &[b"Thumb", b"PieceInfo"]);
    }
    if opts.tags {
        strip(&mut doc, &[b"StructTreeRoot", b"MarkInfo", b"StructParents", b"StructParent"]);
    }
    let mut report = CompressReport { before: plain.len() as u64, ..Default::default() };
    let ids: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| matches!(o, Object::Stream(s) if name(&s.dict, b"Subtype") == Some(b"Image"))).map(|(id, _)| *id).collect();
    report.images = ids.len() as u32;
    // Avant de toucher aux images : deux exemplaires réduits autrement ne se ressembleraient plus.
    report.duplicates = merge_duplicates(&mut doc);
    if opts.images.is_some() || opts.gray {
        // Sans réglage des images, seul le gris est demandé : bonne qualité, même taille.
        let t = opts.images.unwrap_or(ImageTarget { dpi: f32::MAX, quality: 90 });
        let place = placements(&doc);
        let max_side = (longest_page.max(72.0) / 72.0 * t.dpi.max(36.0)) as f64;
        for id in ids {
            let Ok(Object::Stream(s)) = doc.get_object(id) else { continue };
            let (w, h) = (int(&s.dict, b"Width").unwrap_or(0), int(&s.dict, b"Height").unwrap_or(0));
            let page = max_side / w.max(h).max(1) as f64;
            let scale = place.dpi(&id, w, h).map_or(page, |dpi| (t.dpi.max(36.0) / dpi) as f64);
            if let Some(new) = recompress(&doc, s, scale, t.quality, opts.gray) {
                doc.objects.insert(id, Object::Stream(new));
                report.images_recompressed += 1;
            }
        }
    }
    // Sans perte : flux non compressés compressés, objets que plus rien ne référence retirés.
    doc.compress();
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_with_options(&mut out, lopdf::SaveOptions::builder().use_object_streams(true).use_xref_streams(true).compression_level(9).build())
        .context("écriture du document compressé")?;
    report.after = out.len() as u64;
    Ok((out, report))
}
