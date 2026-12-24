//! Phase 2, « Modifier les propriétés » : titre, auteur, sujet et mots-clés, dans /Info et dans les
//! métadonnées XMP quand le document en a (les deux doivent dire la même chose, surtout en PDF/A).

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use serde::{Deserialize, Serialize};

use crate::outline::text_string;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Description {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
}

const DC: &str = "http://purl.org/dc/elements/1.1/";
const PDF: &str = "http://ns.adobe.com/pdf/1.3/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().chars().take(500).collect()
}

/// Écrit la description dans un PDF en clair ; `now` : date PDF en UTC (« D:20261224210000Z »).
pub fn describe(plain: &[u8], wanted: &Description, now: &str) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let w = Description { title: clean(&wanted.title), author: clean(&wanted.author), subject: clean(&wanted.subject), keywords: clean(&wanted.keywords) };

    let mut info = match doc.trailer.get(b"Info").ok() {
        Some(Object::Dictionary(d)) => d.clone(),
        Some(Object::Reference(r)) => doc.get_dictionary(*r).cloned().unwrap_or_default(),
        _ => Dictionary::new(),
    };
    for (key, value) in [("Title", &w.title), ("Author", &w.author), ("Subject", &w.subject), ("Keywords", &w.keywords)] {
        if value.is_empty() {
            info.remove(key.as_bytes());
        } else {
            info.set(key, text_string(value));
        }
    }
    info.set("ModDate", text_string(now));
    match doc.trailer.get(b"Info").ok().and_then(|o| o.as_reference().ok()) {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(info));
        }
        None => {
            let id = doc.add_object(Object::Dictionary(info));
            doc.trailer.set("Info", Object::Reference(id));
        }
    }

    if let Some(id) = doc.catalog().ok().and_then(|c| c.get(b"Metadata").ok()).and_then(|o| o.as_reference().ok()) {
        let old = doc.get_object(id).ok().and_then(|o| o.as_stream().ok()).map(|s| s.decompressed_content().unwrap_or_else(|_| s.content.clone()));
        let old = old.and_then(xml_text).unwrap_or_default();
        let stamp = iso_date(now);
        let text = packet(&old, &w, &stamp).unwrap_or_else(|| fresh_packet(&w, &stamp));
        // Jamais compressées : les autres logiciels les lisent sans décoder le PDF.
        let stream = Stream::new(dictionary! {"Type" => "Metadata", "Subtype" => "XML"}, text.into_bytes()).with_compression(false);
        doc.objects.insert(id, Object::Stream(stream));
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// Texte d'un paquet XMP : UTF-8 d'ordinaire, UTF-16 permis (il est alors réécrit en UTF-8).
fn xml_text(b: Vec<u8>) -> Option<String> {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16(&b[2..].as_chunks::<2>().0.iter().map(|c| f(*c)).collect::<Vec<_>>()).ok();
    let text = match b.get(..2) {
        Some([0xFE, 0xFF]) => wide(u16::from_be_bytes),
        Some([0xFF, 0xFE]) => wide(u16::from_le_bytes),
        _ => return String::from_utf8(b).ok(),
    }?;
    Some(text.replace("encoding=\"UTF-16\"", "encoding=\"UTF-8\"").replace("encoding=\"utf-16\"", "encoding=\"UTF-8\""))
}

/// « D:20261224210000Z » → « 2026-12-24T21:00:00Z ».
fn iso_date(d: &str) -> String {
    let n: String = d.chars().filter(char::is_ascii_digit).collect();
    if n.len() < 14 {
        return String::new();
    }
    format!("{}-{}-{}T{}:{}:{}Z", &n[..4], &n[4..6], &n[6..8], &n[8..10], &n[10..12], &n[12..14])
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Préfixes donnés à un espace de noms dans le paquet (« dc », le plus souvent).
fn prefixes(x: &str, uri: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, _) in x.match_indices("xmlns:") {
        let rest = &x[i + 6..];
        let Some(eq) = rest.find('=') else { continue };
        let value = rest[eq + 1..].trim_start();
        if value.get(1..).is_some_and(|v| v.starts_with(uri) && v[uri.len()..].starts_with(['"', '\''])) {
            let p = rest[..eq].trim().to_string();
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// Retire chaque élément `name` (contenu compris) et chaque attribut `name="…"`. None : paquet mal formé.
fn without(mut x: String, name: &str) -> Option<String> {
    let open = format!("<{name}");
    let mut from = 0;
    while let Some(i) = x[from..].find(&open).map(|i| i + from) {
        let after = i + open.len();
        if !x[after..].starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            from = after;
            continue;
        }
        let end = after + x[after..].find('>')?;
        let stop = if x[..end].ends_with('/') { end + 1 } else { let close = format!("</{name}>"); end + x[end..].find(&close)? + close.len() };
        x.replace_range(i..stop, "");
        from = i;
    }
    from = 0;
    while let Some(i) = x[from..].find(name).map(|i| i + from) {
        let after = i + name.len();
        let rest = x[after..].trim_start();
        // Attribut : un blanc avant, « = » puis un guillemet après.
        let quote = rest.strip_prefix('=').map(str::trim_start).and_then(|r| r.chars().next()).filter(|c| matches!(c, '"' | '\''));
        let (true, Some(q)) = (x[..i].ends_with(char::is_whitespace), quote) else {
            from = after;
            continue;
        };
        let start = after + x[after..].find(q)? + 1;
        let stop = start + x[start..].find(q)? + 1;
        x.replace_range(i..stop, "");
        from = i;
    }
    Some(x)
}

/// Bloc rdf:Description qui porte les nouvelles valeurs.
fn block(w: &Description, stamp: &str, rdf: &str, about: &str) -> String {
    let alt = |tag: &str, v: &str| if v.is_empty() { String::new() } else { format!("   <dc:{tag}><{rdf}:Alt><{rdf}:li xml:lang=\"x-default\">{}</{rdf}:li></{rdf}:Alt></dc:{tag}>\n", escape(v)) };
    let mut s = format!("  <{rdf}:Description {rdf}:about=\"{about}\" xmlns:dc=\"{DC}\" xmlns:pdf=\"{PDF}\" xmlns:xmp=\"{XMP}\">\n");
    s += &alt("title", &w.title);
    if !w.author.is_empty() {
        s += &format!("   <dc:creator><{rdf}:Seq><{rdf}:li>{}</{rdf}:li></{rdf}:Seq></dc:creator>\n", escape(&w.author));
    }
    s += &alt("description", &w.subject);
    let words: Vec<&str> = w.keywords.split([',', ';']).map(str::trim).filter(|k| !k.is_empty()).collect();
    if !words.is_empty() {
        s += &format!("   <dc:subject><{rdf}:Bag>{}</{rdf}:Bag></dc:subject>\n", words.iter().map(|k| format!("<{rdf}:li>{}</{rdf}:li>", escape(k))).collect::<String>());
        s += &format!("   <pdf:Keywords>{}</pdf:Keywords>\n", escape(&w.keywords));
    }
    s += &format!("   <xmp:ModifyDate>{stamp}</xmp:ModifyDate>\n   <xmp:MetadataDate>{stamp}</xmp:MetadataDate>\n  </{rdf}:Description>\n");
    s
}

/// Paquet XMP d'origine avec les nouvelles valeurs ; le reste (PDF/A, historique…) est gardé.
fn packet(old: &str, w: &Description, stamp: &str) -> Option<String> {
    let rdf = prefixes(old, RDF).into_iter().next()?;
    let mut x = old.to_string();
    for (uri, usual, names) in [(DC, "dc", &["title", "creator", "description", "subject"][..]), (PDF, "pdf", &["Keywords"]), (XMP, "xmp", &["ModifyDate", "MetadataDate"])] {
        let known = prefixes(old, uri);
        // Notre bloc emploie le préfixe habituel : il ne doit pas désigner autre chose.
        for p in known.iter().map(String::as_str).chain(known.is_empty().then_some(usual)) {
            for n in names {
                x = without(x, &format!("{p}:{n}"))?;
            }
        }
    }
    let about = old.find(&format!("{rdf}:about=")).and_then(|i| {
        let v = old[i + rdf.len() + 7..].trim_start();
        let q = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        v[1..].split(q).next()
    });
    let end = x.rfind(&format!("</{rdf}:RDF>"))?;
    x.insert_str(end, &block(w, stamp, &rdf, about.unwrap_or("")));
    Some(x)
}

fn fresh_packet(w: &Description, stamp: &str) -> String {
    format!("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"{RDF}\">\n{} </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>", block(w, stamp, "rdf", ""))
}
