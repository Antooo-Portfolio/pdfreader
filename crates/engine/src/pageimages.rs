//! Phase 2, « Images de la page » : ajouter, déplacer, redimensionner, pivoter, remplacer et
//! supprimer les images du contenu d'une page.
//!
//! Les images sont lues par PDFium, puis retouchées dans le flux de la page (voir `content`) :
//! seul le dessin de l'image change, le reste de la page n'est pas régénéré. Une image découpée
//! (rognée) garde son cadre quand elle bouge. Un groupe (Form XObject) qui ne contient qu'une image
//! compte comme une image ; les autres images placées dans un groupe ne sont pas modifiables.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use image::{ImageDecoder, ImageFormat, ImageReader, metadata::Orientation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::Frame;
use crate::content::{self, Matrix, Scan, bbox, cm, invert, mul, scan};

const IMAGE_OBJECT: i32 = 3;
const FORM_OBJECT: i32 = 5;

/// Image d'une page. `rect` : partie visible, [x, y, largeur, hauteur] en points depuis le haut à
/// gauche de la page affichée.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageImage {
    pub page: i32,
    #[serde(flatten)]
    pub key: ImageKey,
    pub rect: [f32; 4],
    pub pixels: [u32; 2],
    /// Image penchée (ni droite ni en quart de tour) : à redimensionner en gardant les proportions.
    pub angled: bool,
    /// Placement de l'image elle-même (carré unité → contenu).
    #[serde(skip)]
    placed: Matrix,
}

/// Désigne une image dans la page : matrice de son dessin, rang parmi les dessins de même matrice.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageKey {
    /// Dessinée par un groupe.
    pub group: bool,
    pub matrix: [f32; 6],
    pub nth: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ImageOp {
    /// Image d'un fichier, centrée sur (x, y), à sa taille naturelle (au plus la moitié de la page).
    Add { path: PathBuf, x: f32, y: f32 },
    /// Déplace et redimensionne : la partie visible occupe `rect`.
    Place { image: ImageKey, rect: [f32; 4] },
    /// Quarts de tour horaires autour du centre.
    Rotate { image: ImageKey, quarters: i32 },
    /// Autre image dans le même cadre, proportions gardées.
    Replace { image: ImageKey, path: PathBuf },
    Delete { image: ImageKey },
}

fn close(a: &[f32; 6], b: &[f32; 6]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 0.02 + 2e-4 * x.abs().max(y.abs()))
}

fn object_matrix(b: &dyn PdfiumLibraryBindings, o: FPDF_PAGEOBJECT) -> Matrix {
    let mut m = FS_MATRIX { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
    unsafe { b.FPDFPageObj_GetMatrix(o, &mut m) };
    [m.a as f64, m.b as f64, m.c as f64, m.d as f64, m.e as f64, m.f as f64]
}

/// `r` réduit à ce que laissent voir les découpes de l'objet (rectangles englobants).
fn clipped(b: &dyn PdfiumLibraryBindings, o: FPDF_PAGEOBJECT, to_page: &Matrix, mut r: [f64; 4]) -> [f64; 4] {
    let clip = unsafe { b.FPDFPageObj_GetClipPath(o) };
    if clip.is_null() {
        return r;
    }
    for i in 0..unsafe { b.FPDFClipPath_CountPaths(clip) } {
        let mut c = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for j in 0..unsafe { b.FPDFClipPath_CountPathSegments(clip, i) } {
            let seg = unsafe { b.FPDFClipPath_GetPathSegment(clip, i, j) };
            let (mut x, mut y) = (0f32, 0f32);
            if !seg.is_null() && unsafe { b.FPDFPathSegment_GetPoint(seg, &mut x, &mut y) } != 0 {
                let (x, y) = content::point(to_page, x as f64, y as f64);
                c = [c[0].min(x), c[1].min(y), c[2].max(x), c[3].max(y)];
            }
        }
        if c[0] <= c[2] {
            r = [r[0].max(c[0]), r[1].max(c[1]), r[2].min(c[2]), r[3].min(c[3])];
        }
    }
    r
}

/// Images modifiables de la page, dans l'ordre du dessin (la dernière est au-dessus).
pub fn list(page: &PdfPage, index: i32) -> Vec<PageImage> {
    let b = raw_bindings();
    let h = page.raw_handle();
    let frame = Frame::of(page);
    let back = invert(&frame.matrix()).unwrap_or(content::IDENTITY);
    let mut seen: Vec<(bool, [f32; 6])> = Vec::new();
    let mut out = Vec::new();
    for i in 0..unsafe { b.FPDFPage_CountObjects(h) } {
        let o = unsafe { b.FPDFPage_GetObject(h, i) };
        let kind = if o.is_null() { 0 } else { unsafe { b.FPDFPageObj_GetType(o) } };
        if kind != IMAGE_OBJECT && kind != FORM_OBJECT {
            continue;
        }
        let group = kind == FORM_OBJECT;
        let m = object_matrix(b, o);
        let matrix = m.map(|v| v as f32);
        let nth = seen.iter().filter(|(g, s)| *g == group && close(s, &matrix)).count();
        seen.push((group, matrix));
        // Image du groupe, s'il n'en contient qu'une et rien d'autre.
        let (image, placed) = if group {
            let child = if unsafe { b.FPDFFormObj_CountObjects(o) } == 1 { unsafe { b.FPDFFormObj_GetObject(o, 0) } } else { std::ptr::null_mut() };
            if child.is_null() || unsafe { b.FPDFPageObj_GetType(child) } != IMAGE_OBJECT {
                continue;
            }
            (child, mul(&object_matrix(b, child), &m))
        } else {
            (o, m)
        };
        let mut r = clipped(b, o, &content::IDENTITY, bbox(&placed, &[0.0, 0.0, 1.0, 1.0]));
        if group {
            r = clipped(b, image, &m, r);
        }
        let v = mul(&placed, &back);
        let rect = frame.rect_to_top(r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32);
        if r[2] - r[0] < 0.5 || r[3] - r[1] < 0.5 || rect[0] >= frame.width() || rect[1] >= frame.height() || rect[0] + rect[2] <= 0.0 || rect[1] + rect[3] <= 0.0 {
            continue;
        }
        let (mut pw, mut ph) = (0u32, 0u32);
        unsafe { b.FPDFImageObj_GetImagePixelSize(image, &mut pw, &mut ph) };
        out.push(PageImage { page: index, key: ImageKey { group, matrix, nth }, rect, pixels: [pw, ph], angled: !aligned(&v), placed });
    }
    out
}

/// Image droite ou en quart de tour ?
fn aligned(m: &Matrix) -> bool {
    let k = m[..4].iter().fold(0f64, |a, v| a.max(v.abs())) * 1e-3;
    (m[1].abs() < k && m[2].abs() < k) || (m[0].abs() < k && m[3].abs() < k)
}

/// Rang, dans la liste, de l'image dont le placement est le plus proche de `m`.
pub fn nearest(list: &[PageImage], m: &Matrix) -> Option<usize> {
    let gap = |i: &PageImage| i.placed.iter().zip(m).map(|(a, b)| (a - b).abs()).sum::<f64>();
    list.iter().enumerate().rev().min_by(|a, b| gap(a.1).total_cmp(&gap(b.1))).filter(|(_, i)| gap(i) < 1.5).map(|(i, _)| i)
}

/* ---------------------------------------------------------------- fichier image */

struct Picture {
    image: Stream,
    mask: Option<Stream>,
    /// Redresse les pixels (orientation EXIF) dans le carré unité.
    upright: Matrix,
    /// Taille naturelle, image redressée (points).
    size: (f64, f64),
}

/// Nombre de composantes d'un JPEG (segment SOF).
fn jpeg_components(b: &[u8]) -> Option<u8> {
    let mut i = 2;
    loop {
        while *b.get(i)? != 0xFF {
            i += 1;
        }
        while *b.get(i)? == 0xFF {
            i += 1;
        }
        let m = b[i];
        i += 1;
        if m == 1 || (0xD0..=0xD9).contains(&m) {
            continue;
        }
        let len = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            return b.get(i + 7).copied();
        }
        i += len.max(2);
    }
}

fn xobject(w: u32, h: u32, space: &str, data: Vec<u8>) -> Stream {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XObject".to_vec()));
    d.set("Subtype", Object::Name(b"Image".to_vec()));
    d.set("Width", Object::Integer(w as i64));
    d.set("Height", Object::Integer(h as i64));
    d.set("ColorSpace", Object::Name(space.as_bytes().to_vec()));
    d.set("BitsPerComponent", Object::Integer(8));
    Stream::new(d, data)
}

/// Matrice du carré unité qui redresse une photo, et si elle échange largeur et hauteur.
fn upright(o: Orientation) -> (Matrix, bool) {
    match o {
        Orientation::NoTransforms => (content::IDENTITY, false),
        Orientation::Rotate90 => ([0.0, -1.0, 1.0, 0.0, 0.0, 1.0], true),
        Orientation::Rotate180 => ([-1.0, 0.0, 0.0, -1.0, 1.0, 1.0], false),
        Orientation::Rotate270 => ([0.0, 1.0, -1.0, 0.0, 1.0, 0.0], true),
        Orientation::FlipHorizontal => ([-1.0, 0.0, 0.0, 1.0, 1.0, 0.0], false),
        Orientation::FlipVertical => ([1.0, 0.0, 0.0, -1.0, 0.0, 1.0], false),
        Orientation::Rotate90FlipH => ([0.0, -1.0, -1.0, 0.0, 1.0, 1.0], true),
        Orientation::Rotate270FlipH => ([0.0, 1.0, 1.0, 0.0, 0.0, 0.0], true),
    }
}

fn load(path: &Path) -> Result<Picture> {
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > crate::images::MAX_FILE {
        bail!("image_too_big");
    }
    let bytes = std::fs::read(path).context("bad_image")?;
    let fmt = image::guess_format(&bytes).context("bad_image")?;
    if !matches!(fmt, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Bmp | ImageFormat::Gif | ImageFormat::Tiff) {
        bail!("bad_image");
    }
    let mut decoder = ImageReader::with_format(Cursor::new(&bytes), fmt).into_decoder().context("bad_image")?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        bail!("bad_image");
    }
    if w as u64 * h as u64 > crate::images::MAX_PIXELS {
        bail!("image_too_big");
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let (upright, turned) = upright(orientation);
    let (dx, dy) = crate::images::density(&bytes, fmt).unwrap_or((96.0, 96.0));
    let (nw, nh) = (w as f64 * 72.0 / dx as f64, h as f64 * 72.0 / dy as f64);
    let size = if turned { (nh, nw) } else { (nw, nh) };

    // JPEG gris ou RVB : intégré tel quel, sans perte.
    if fmt == ImageFormat::Jpeg
        && let Some(space) = match jpeg_components(&bytes) {
            Some(1) => Some("DeviceGray"),
            Some(3) => Some("DeviceRGB"),
            _ => None,
        }
    {
        // Entièrement décodé une fois : un fichier abîmé est refusé ici plutôt qu'affiché vide.
        image::DynamicImage::from_decoder(decoder).context("bad_image")?;
        let mut image = xobject(w, h, space, bytes);
        image.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        return Ok(Picture { image: image.with_compression(false), mask: None, upright, size });
    }
    let img = image::DynamicImage::from_decoder(decoder).context("bad_image")?;
    let gray = !img.color().has_color();
    let rgba = img.to_rgba8();
    let mask = rgba.pixels().any(|p| p.0[3] != 255).then(|| xobject(w, h, "DeviceGray", rgba.pixels().map(|p| p.0[3]).collect()));
    let image = if gray {
        xobject(w, h, "DeviceGray", rgba.pixels().map(|p| p.0[0]).collect())
    } else {
        xobject(w, h, "DeviceRGB", rgba.pixels().flat_map(|p| [p.0[0], p.0[1], p.0[2]]).collect())
    };
    let deflate = |mut s: Stream| -> Result<Stream> {
        s.compress().context("compression de l'image")?;
        Ok(s)
    };
    Ok(Picture { image: deflate(image)?, mask: mask.map(deflate).transpose()?, upright, size })
}

/* ---------------------------------------------------------------- page (lopdf) */

/// Dictionnaire (copie) désigné par une valeur, directe ou par référence.
fn dict_at(doc: &Document, o: Option<&Object>) -> Option<Dictionary> {
    match o? {
        Object::Dictionary(d) => Some(d.clone()),
        Object::Reference(r) => doc.get_dictionary(*r).ok().cloned(),
        _ => None,
    }
}

/// Ressources de la page (héritées comprises), copiées : la page aura les siennes.
fn resources(doc: &Document, page: ObjectId) -> Dictionary {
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

/// Contenu décodé de la page (flux mis bout à bout).
fn page_content(doc: &Document, page: ObjectId) -> Result<Vec<u8>> {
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
        out.extend(s.decompressed_content().context("contenu de la page illisible")?);
        out.push(b'\n');
    }
    Ok(out)
}

fn splice(s: &[u8], from: usize, to: usize, with: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + with.len());
    out.extend_from_slice(&s[..from]);
    out.extend_from_slice(with.as_bytes());
    out.extend_from_slice(&s[to..]);
    out
}

/// Ajoute `text` après le contenu, dans l'état de départ de la page.
fn append(s: &[u8], sc: &Scan, text: &str) -> Vec<u8> {
    let root = &sc.levels[0];
    let mut out = Vec::with_capacity(s.len() + text.len() + 16);
    let neutral = sc.open == 0 && root.state.is_empty() && root.clips.is_empty();
    if !neutral {
        out.extend_from_slice(b"q\n");
    }
    out.extend_from_slice(s);
    if !neutral {
        for _ in 0..=sc.open {
            out.extend_from_slice(b"\nQ");
        }
    }
    out.push(b'\n');
    out.extend_from_slice(text.as_bytes());
    out.push(b'\n');
    out
}

/// Déplace le dessin `i` (avec sa propre découpe) par la transformation `delta` du contenu ;
/// `to` : rectangle qu'il occupera.
fn transform(s: &[u8], sc: &Scan, i: usize, delta: &Matrix, to: &[f64; 4]) -> Result<Vec<u8>> {
    let d = &sc.draws[i];
    let chain = sc.chain(d.level);
    // Bloc q … Q le plus large qui ne dessine que cette image : sa découpe lui appartient.
    let own = chain.iter().position(|l| *l != 0 && sc.levels[*l].paints == 1 && sc.levels[*l].end.is_some());
    let (from, end, ctm, outer) = match own {
        Some(k) => {
            let l = &sc.levels[chain[k]];
            (l.start, l.end.unwrap_or(d.end), l.ctm, &chain[..k])
        }
        None => (d.start, d.end, d.ctm, &chain[..]),
    };
    let x = mul(&mul(&ctm, delta), &invert(&ctm).context("matrice de l'image non inversible")?);
    let raw = &s[from..end];
    let block = |lead: &[u8], tail: &[u8]| -> Vec<u8> { [lead, cm(&x).as_bytes(), b"\n", raw, tail].concat() };
    // Découpe partagée avec d'autres dessins, et qui couperait l'image à sa nouvelle place ?
    let hides = |l: &usize| sc.levels[*l].clips.iter().any(|(at, c)| *at < from && (to[0] < c[0] - 0.5 || to[1] < c[1] - 0.5 || to[2] > c[2] + 0.5 || to[3] > c[3] + 0.5));
    let Some(k) = outer.iter().position(hides) else {
        return Ok([&s[..from], &block(b"q ", b"\nQ"), &s[end..]].concat());
    };
    // Le dessin sort du bloc découpé : il est refait juste après, avec le même état graphique.
    let k = if outer[k..].iter().any(|l| *l != 0 && sc.levels[*l].end.is_none()) { 0 } else { k };
    let mut lead = b"q ".to_vec();
    for l in &outer[k..] {
        for (a, b) in sc.levels[*l].state.iter().filter(|(a, _)| *a < from) {
            lead.extend_from_slice(&s[*a..*b]);
            lead.push(b' ');
        }
    }
    let moved = block(&lead, b"\nQ");
    let level = &sc.levels[outer[k]];
    if outer[k] != 0
        && let Some(stop) = level.end
    {
        return Ok([&s[..from], b" ", &s[end..stop], b"\n", &moved, b"\n", &s[stop..]].concat());
    }
    let mut out = b"q\n".to_vec();
    out.extend_from_slice(&s[..from]);
    out.push(b' ');
    out.extend_from_slice(&s[end..]);
    for _ in 0..=sc.open {
        out.extend_from_slice(b"\nQ");
    }
    out.push(b'\n');
    out.extend_from_slice(&moved);
    out.push(b'\n');
    Ok(out)
}

/// Rectangle [x, y, largeur, hauteur] depuis le haut → [gauche, bas, droite, haut] « up ».
fn up(frame: &Frame, r: &[f32; 4]) -> [f64; 4] {
    let h = frame.height() as f64;
    let [x, y, w, hh] = r.map(|v| v as f64);
    [x, h - y - hh, x + w, h - y]
}

/// Applique `op` à la page `page` d'un PDF en clair. `images` : liste relue sur le même document.
/// Renvoie le fichier et le placement de l'image touchée (absent après une suppression).
pub fn apply(plain: &[u8], page: i32, frame: &Frame, images: &[PageImage], op: &ImageOp) -> Result<(Vec<u8>, Option<Matrix>)> {
    // L'image choisie est cherchée avant tout travail.
    let picked = match op {
        ImageOp::Add { .. } => None,
        ImageOp::Place { image, .. } | ImageOp::Rotate { image, .. } | ImageOp::Replace { image, .. } | ImageOp::Delete { image } => {
            Some(images.iter().find(|i| i.key.group == image.group && i.key.nth == image.nth && close(&i.key.matrix, &image.matrix)).context("stale")?)
        }
    };
    let picture = match op {
        ImageOp::Add { path, .. } | ImageOp::Replace { path, .. } => Some(load(path)?),
        _ => None,
    };
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let pid = usize::try_from(page).ok().and_then(|p| doc.get_pages().into_values().nth(p)).context("bad_page")?;
    let mut res = resources(&doc, pid);
    let mut xobjects = dict_at(&doc, res.get(b"XObject").ok()).unwrap_or_default();
    let mut s = page_content(&doc, pid)?;
    let sc = scan(&mut s);

    let view = frame.matrix();
    let back = invert(&view).context("page sans surface")?;
    // Dessin correspondant dans le flux.
    let target = match picked {
        None => None,
        Some(img) => {
            let is_group = |n: &Vec<u8>| xobjects.get(n).ok().and_then(|o| o.as_reference().ok()).and_then(|r| doc.get_object(r).ok()).and_then(|o| o.as_stream().ok()).and_then(|s| s.dict.get(b"Subtype").ok()).and_then(|t| t.as_name().ok()).map(|t| t == b"Form");
            let same: Vec<usize> = (0..sc.draws.len())
                .filter(|i| {
                    let d = &sc.draws[*i];
                    let group = d.name.as_ref().map_or(Some(false), is_group);
                    group == Some(img.key.group) && close(&d.ctm.map(|v| v as f32), &img.key.matrix)
                })
                .collect();
            Some((*same.get(img.key.nth).context("not_found")?, img))
        }
    };
    let fresh = (0..).map(|n| format!("PRImg{n}")).find(|n| !xobjects.has(n.as_bytes())).unwrap_or_default();
    let mut dropped = None;
    let (out, placed) = match (op, target) {
        (ImageOp::Add { x, y, .. }, _) => {
            let p = picture.as_ref().context("bad_image")?;
            let (pw, ph) = (frame.width() as f64, frame.height() as f64);
            let k = (pw * 0.5 / p.size.0).min(ph * 0.5 / p.size.1).min(1.0).max(8.0 / p.size.0.min(p.size.1).max(1e-6)).min(pw / p.size.0).min(ph / p.size.1);
            let (w, h) = (p.size.0 * k, p.size.1 * k);
            let left = (*x as f64 - w / 2.0).clamp(0.0, (pw - w).max(0.0));
            let bottom = (ph - *y as f64 - h / 2.0).clamp(0.0, (ph - h).max(0.0));
            let m = mul(&mul(&p.upright, &[w, 0.0, 0.0, h, left, bottom]), &view);
            (append(&s, &sc, &format!("q {} /{fresh} Do Q", cm(&m))), Some(m))
        }
        (ImageOp::Place { .. } | ImageOp::Rotate { .. }, Some((i, img))) => {
            let v = up(frame, &img.rect);
            let (w, h) = (v[2] - v[0], v[3] - v[1]);
            let dv = match op {
                ImageOp::Place { rect, .. } => {
                    if !rect.iter().all(|v| v.is_finite()) || rect[2] < 2.0 || rect[3] < 2.0 {
                        bail!("bad_rect");
                    }
                    let t = up(frame, rect);
                    let (kx, ky) = ((t[2] - t[0]) / w, (t[3] - t[1]) / h);
                    // Penchée : un étirement inégal la déformerait.
                    let (kx, ky) = if img.angled { (kx.min(ky), kx.min(ky)) } else { (kx, ky) };
                    [kx, 0.0, 0.0, ky, t[0] - v[0] * kx, t[1] - v[1] * ky]
                }
                ImageOp::Rotate { quarters, .. } => {
                    let (cx, cy) = ((v[0] + v[2]) / 2.0, (v[1] + v[3]) / 2.0);
                    let (c, sn) = [(1.0, 0.0), (0.0, -1.0), (-1.0, 0.0), (0.0, 1.0)][quarters.rem_euclid(4) as usize];
                    [c, sn, -sn, c, cx - cx * c + cy * sn, cy - cx * sn - cy * c]
                }
                _ => bail!("opération inattendue"),
            };
            let delta = mul(&mul(&back, &dv), &view);
            let to = bbox(&view, &bbox(&dv, &v));
            (transform(&s, &sc, i, &delta, &to)?, Some(mul(&img.placed, &delta)))
        }
        (ImageOp::Replace { .. }, Some((i, img))) => {
            let p = picture.as_ref().context("bad_image")?;
            let d = &sc.draws[i];
            let mv = mul(&img.placed, &back);
            let ratio = p.size.0 / p.size.1;
            let m = if aligned(&mv) {
                // Droite à l'affichage, dans la partie visible de l'ancienne.
                let v = up(frame, &img.rect);
                let (w, h) = (v[2] - v[0], v[3] - v[1]);
                let (nw, nh) = if w / h > ratio { (h * ratio, h) } else { (w, w / ratio) };
                mul(&[nw, 0.0, 0.0, nh, v[0] + (w - nw) / 2.0, v[1] + (h - nh) / 2.0], &view)
            } else {
                // Penchée comme l'ancienne ; jamais en miroir.
                let (sx, sy) = (mv[0].hypot(mv[1]), mv[2].hypot(mv[3]));
                let (u, v) = if sx / sy > ratio { (sy * ratio / sx, 1.0) } else { (1.0, sx / ratio / sy) };
                let sub = [u, 0.0, 0.0, v, (1.0 - u) / 2.0, (1.0 - v) / 2.0];
                let flip = if mv[0] * mv[3] - mv[1] * mv[2] < 0.0 { [1.0, 0.0, 0.0, -1.0, 0.0, 1.0] } else { content::IDENTITY };
                mul(&mul(&flip, &sub), &img.placed)
            };
            let m = mul(&p.upright, &m);
            let t = mul(&m, &invert(&d.ctm).context("matrice de l'image non inversible")?);
            dropped = d.name.clone();
            (splice(&s, d.start, d.end, &format!("q {} /{fresh} Do Q", cm(&t))), Some(m))
        }
        (ImageOp::Delete { .. }, Some((i, _))) => {
            let d = &sc.draws[i];
            dropped = d.name.clone();
            (splice(&s, d.start, d.end, " "), None)
        }
        _ => bail!("stale"),
    };

    if let Some(p) = picture {
        let mut image = p.image;
        if let Some(mask) = p.mask {
            let id = doc.add_object(Object::Stream(mask));
            image.dict.set("SMask", Object::Reference(id));
        }
        let id = doc.add_object(Object::Stream(image));
        xobjects.set(fresh, Object::Reference(id));
    }
    // L'ancienne image quitte la page si plus rien ne la dessine : elle disparaît alors du fichier.
    if let Some(n) = dropped
        && sc.draws.iter().filter(|d| d.name.as_ref() == Some(&n)).count() == 1
    {
        xobjects.remove(&n);
    }
    res.set("XObject", Object::Dictionary(xobjects));
    let mut stream = Stream::new(Dictionary::new(), out);
    let _ = stream.compress();
    let cid = doc.add_object(Object::Stream(stream));
    let d = doc.get_dictionary_mut(pid)?;
    d.set("Resources", Object::Dictionary(res));
    d.set("Contents", Object::Reference(cid));
    doc.prune_objects();
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).context("écriture du document")?;
    Ok((bytes, placed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La matrice donne la même image que le redressement des pixels.
    #[test]
    fn photos_are_turned_upright() {
        use Orientation::*;
        let src = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(3, 2, |x, y| image::Rgb([x as u8, y as u8, 0])));
        for o in [NoTransforms, Rotate90, Rotate180, Rotate270, FlipHorizontal, FlipVertical, Rotate90FlipH, Rotate270FlipH] {
            let mut turned = src.clone();
            turned.apply_orientation(o);
            let turned = turned.to_rgb8();
            let (m, swap) = upright(o);
            assert_eq!(swap, turned.width() == 2, "{o:?}");
            for (x, y, p) in src.to_rgb8().enumerate_pixels() {
                // Centre du pixel dans le carré unité (vertical vers le haut).
                let (u, v) = content::point(&m, (x as f64 + 0.5) / 3.0, 1.0 - (y as f64 + 0.5) / 2.0);
                let (w, h) = (turned.width() as f64, turned.height() as f64);
                assert_eq!(turned.get_pixel((u * w) as u32, ((1.0 - v) * h) as u32), p, "{o:?}");
            }
        }
    }
}
