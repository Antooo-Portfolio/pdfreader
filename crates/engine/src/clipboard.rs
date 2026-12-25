//! Contenu du presse-papiers de Windows, lu seulement quand l'utilisateur le demande : fichiers
//! copiés dans l'Explorateur, texte, image.

use std::io::Cursor;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use image::codecs::bmp::BmpDecoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::w;

use crate::images::{MAX_FILE, MAX_PIXELS};

#[derive(Default)]
pub struct Clipboard {
    pub files: Vec<PathBuf>,
    pub text: Option<String>,
    pub image: Option<Picture>,
}

/// Image du presse-papiers, en PNG.
#[derive(Clone)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// La même, réduite pour l'aperçu (PNG).
    pub preview: Vec<u8>,
}

/// Le presse-papiers est refermé quoi qu'il arrive.
struct Open;

impl Open {
    fn new() -> Result<Self> {
        // Un autre programme peut le tenir ouvert un court instant.
        for _ in 0..10 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        bail!("clipboard_busy")
    }

    /// Copie des octets d'un format.
    fn bytes(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            IsClipboardFormatAvailable(format).ok()?;
            let h = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(h);
            if size == 0 || size as u64 > MAX_FILE * 2 {
                return None;
            }
            let p = GlobalLock(h) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, size).to_vec();
            let _ = GlobalUnlock(h);
            Some(v)
        }
    }

    fn files(&self) -> Vec<PathBuf> {
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP.0.into()).is_err() {
                return Vec::new();
            }
            let Ok(h) = GetClipboardData(CF_HDROP.0.into()) else { return Vec::new() };
            let drop = HDROP(h.0);
            let count = DragQueryFileW(drop, u32::MAX, None).min(500);
            (0..count)
                .filter_map(|i| {
                    let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                    let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                    (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
                })
                .collect()
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// Lit le presse-papiers. Des fichiers copiés passent avant tout ; sinon le texte et l'image, qui
/// peuvent être là tous les deux (cellules d'un tableur).
pub fn read() -> Result<Clipboard> {
    let (text, png, dib) = {
        let open = Open::new()?;
        let files = open.files();
        if !files.is_empty() {
            return Ok(Clipboard { files, ..Default::default() });
        }
        let png = open.bytes(unsafe { RegisterClipboardFormatW(w!("PNG")) });
        let dib = open.bytes(CF_DIB.0.into());
        (open.bytes(CF_UNICODETEXT.0.into()), png, dib)
    };
    let text = text.map(|b| text_of(&b)).filter(|t| !t.trim().is_empty());
    // Le PNG garde la transparence ; l'image de Windows (DIB) est toujours là.
    let image = png.and_then(|b| picture(b).ok()).or_else(|| dib.and_then(|b| picture_from_dib(&b).ok()));
    Ok(Clipboard { files: Vec::new(), text, image })
}

fn text_of(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// Image PNG, vérifiée et accompagnée de son aperçu.
pub fn picture(png: Vec<u8>) -> Result<Picture> {
    let decoder = ImageReader::with_format(Cursor::new(&png), ImageFormat::Png).into_decoder().context("image illisible")?;
    let img = decode(decoder)?;
    Ok(Picture { width: img.width(), height: img.height(), preview: preview(&img)?, png })
}

/// Image de Windows (DIB : un fichier BMP sans son en-tête), convertie en PNG.
pub fn picture_from_dib(dib: &[u8]) -> Result<Picture> {
    let img = decode(BmpDecoder::new_without_file_header(Cursor::new(dib)).context("image illisible")?)?;
    Ok(Picture { width: img.width(), height: img.height(), preview: preview(&img)?, png: encode(&img)? })
}

fn decode(d: impl ImageDecoder) -> Result<DynamicImage> {
    let (w, h) = d.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        bail!("image_too_big");
    }
    DynamicImage::from_decoder(d).context("image illisible")
}

fn encode(img: &DynamicImage) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    img.write_with_encoder(PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive))?;
    Ok(out)
}

fn preview(img: &DynamicImage) -> Result<Vec<u8>> {
    const SIDE: u32 = 640;
    if img.width().max(img.height()) <= SIDE { encode(img) } else { encode(&img.thumbnail(SIDE, SIDE)) }
}
