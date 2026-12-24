//! Phase 2, « Modifier les propriétés » : /Info et XMP disent la même chose, le reste est gardé.

use crate::common::pdfium;
use lopdf::{Document, Object, Stream, dictionary};
use pdfreader_engine::metadata::{Description, describe};
use pdfreader_engine::properties::properties;

fn file(xmp: Option<&str>) -> Vec<u8> {
    file_with(xmp.map(|x| x.as_bytes().to_vec()))
}

fn file_with(xmp: Option<Vec<u8>>) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let tree = d.new_object_id();
    let page = d.add_object(dictionary! {"Type"=>"Page","Parent"=>tree,"MediaBox"=>vec![0.into(),0.into(),300.into(),400.into()]});
    d.objects.insert(tree, dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![page.into()]}.into());
    let mut c = dictionary! {"Type"=>"Catalog","Pages"=>tree};
    if let Some(x) = xmp {
        let mut s = Stream::new(dictionary! {"Type"=>"Metadata","Subtype"=>"XML"}, x);
        s.compress().unwrap();
        let id = d.add_object(s);
        c.set("Metadata", id);
    }
    let c = d.add_object(c);
    d.trailer.set("Root", c);
    let info = d.add_object(dictionary! {"Title"=>Object::string_literal("Ancien"),"Author"=>Object::string_literal("Ancien auteur"),"Creator"=>Object::string_literal("Outil"),"Service"=>Object::string_literal("garde")});
    d.trailer.set("Info", info);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

fn xmp(b: &[u8]) -> String {
    let d = Document::load_mem(b).unwrap();
    let id = d.catalog().unwrap().get(b"Metadata").unwrap().as_reference().unwrap();
    let s = d.get_object(id).unwrap().as_stream().unwrap();
    assert!(s.dict.get(b"Filter").is_err(), "XMP compressé");
    String::from_utf8(s.content.clone()).unwrap()
}

const NOW: &str = "D:20261224210000Z";

fn wanted() -> Description {
    Description { title: "Été <2026> & suite".into(), author: "Zoé".into(), subject: String::new(), keywords: "bail, loyer ; \"clé\"".into() }
}

#[test]
fn info_is_written_and_the_rest_kept() {
    let p = pdfium();
    let b = describe(&file(None), &wanted(), NOW).unwrap();
    let doc = p.load_pdf_from_byte_slice(&b, None).unwrap();
    let got = properties(&doc, std::path::Path::new("absent.pdf"));
    assert_eq!((got.title.as_str(), got.author.as_str(), got.subject.as_str(), got.keywords.as_str()), ("Été <2026> & suite", "Zoé", "", "bail, loyer ; \"clé\""));
    assert_eq!((got.creator.as_str(), got.modified.as_str()), ("Outil", NOW));
    let d = Document::load_mem(&b).unwrap();
    let info = d.get_dictionary(d.trailer.get(b"Info").unwrap().as_reference().unwrap()).unwrap();
    assert!(info.get(b"Service").is_ok() && info.get(b"Subject").is_err());
    assert!(d.catalog().unwrap().get(b"Metadata").is_err());
}

#[test]
fn xmp_follows_and_keeps_what_it_does_not_know() {
    // Valeurs en éléments, en attributs, avec un préfixe inhabituel ; PDF/A et propriété inconnue gardés.
    let old = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="uuid:7" xmlns:dcx="http://purl.org/dc/elements/1.1/" xmlns:pdf="http://ns.adobe.com/pdf/1.3/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" pdf:Keywords="vieux" pdf:Producer="Usine" xmp:ModifyDate='2001-01-01T00:00:00Z' pdfaid:part="2">
<dcx:title><rdf:Alt><rdf:li xml:lang="x-default">Ancien</rdf:li><rdf:li xml:lang="en">Old</rdf:li></rdf:Alt></dcx:title><dcx:titleNote>reste</dcx:titleNote><dcx:description/><dcx:subject><rdf:Bag><rdf:li>vieux</rdf:li></rdf:Bag></dcx:subject><dcx:format>application/pdf</dcx:format>
</rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
    let b = describe(&file(Some(old)), &wanted(), NOW).unwrap();
    let x = xmp(&b);
    for gone in ["Ancien", "Old", "vieux", "2001-01-01"] {
        assert!(!x.contains(gone), "{gone} : {x}");
    }
    for kept in ["pdfaid:part=\"2\"", "pdf:Producer=\"Usine\"", "<dcx:format>application/pdf", "<dcx:titleNote>reste", "<?xpacket end="] {
        assert!(x.contains(kept), "{kept} : {x}");
    }
    assert!(x.contains("Été &lt;2026&gt; &amp; suite") && x.contains("<rdf:li>loyer</rdf:li>") && x.contains("rdf:about=\"uuid:7\" xmlns:dc="));
    assert!(x.contains("<xmp:ModifyDate>2026-12-24T21:00:00Z") && !x.contains("dc:description"));
    // Une seconde modification remplace la première.
    let again = xmp(&describe(&b, &Description { title: "Final".into(), ..Default::default() }, NOW).unwrap());
    assert!(again.contains(">Final<") && !again.contains("Zoé") && !again.contains("loyer") && again.matches("ModifyDate>").count() == 2, "{again}");
}

#[test]
fn a_packet_in_utf16_keeps_its_content() {
    let old = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" pdfaid:part="1"/></rdf:RDF>"#;
    let wide: Vec<u8> = [0xFE, 0xFF].into_iter().chain(old.encode_utf16().flat_map(u16::to_be_bytes)).collect();
    let x = xmp(&describe(&file_with(Some(wide)), &wanted(), NOW).unwrap());
    assert!(x.contains("pdfaid:part=\"1\"") && x.contains("Zoé"), "{x}");
}

#[test]
fn a_broken_packet_is_replaced() {
    for old in ["pas du XML", "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><dc:title>sans fin</rdf:RDF>"] {
        let x = xmp(&describe(&file(Some(old)), &wanted(), NOW).unwrap());
        assert!(x.starts_with("<?xpacket begin") && x.contains("Zoé") && !x.contains("sans fin"), "{x}");
    }
}
