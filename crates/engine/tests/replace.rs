//! Phase 2, « Remplacer des pages » : la page prend le contenu d'une autre, mais ses signets, ses
//! liens, ses champs et ses commentaires restent ; rien de l'ancien contenu ne reste dans le fichier.

use crate::common::{corpus, pdfium};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::replace::replace;

fn bytes(d: &mut Document) -> Vec<u8> {
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

fn note(d: &mut Document, text: &str) -> Object {
    d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Text","Rect"=>vec![10.into(),10.into(),30.into(),30.into()],"Contents"=>Object::string_literal(text)}).into()
}

/// Trois pages balisées ; la deuxième porte un signet, un lien, un champ, une note, et reçoit un lien
/// de la première. Rotation et rognage hérités de l'arbre des pages.
fn target(inline_tree: bool) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let (tree, root, cat) = (d.new_object_id(), d.new_object_id(), d.new_object_id());
    let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let ids: Vec<ObjectId> = (0..3).map(|_| d.new_object_id()).collect();
    let mut elements: Vec<Object> = Vec::new();
    let mut nums: Vec<Object> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let c = d.add_object(Stream::new(dictionary! {}, format!("/P <</MCID 0>> BDC BT /F 20 Tf 40 700 Td (ANCIEN{i}) Tj ET EMC").into_bytes()));
        let mut page = dictionary! {"Type"=>"Page","Parent"=>tree,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>c,"StructParents"=>i as i64,"Resources"=>dictionary!{"Font"=>dictionary!{"F"=>font}}};
        if i == 0 {
            let l = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Link","Rect"=>vec![10.into(),10.into(),90.into(),30.into()],"Dest"=>vec![ids[1].into(),"Fit".into()]});
            page.set("Annots", vec![l.into()]);
        }
        if i == 1 {
            let l = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Link","Rect"=>vec![10.into(),40.into(),90.into(),60.into()],"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("https://exemple.fr/")}});
            let w = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Tx","T"=>Object::string_literal("nom"),"V"=>Object::string_literal("Durand"),"Rect"=>vec![100.into(),100.into(),300.into(),120.into()],"P"=>*id});
            let n = note(&mut d, "NOTEANCIENNE");
            page.set("Annots", vec![l.into(), w.into(), n]);
            page.set("PieceInfo", dictionary! {"App"=>dictionary!{"Private"=>Object::string_literal("PRIVEANCIEN")}});
            let form = d.add_object(dictionary! {"Fields"=>vec![w.into()]});
            d.objects.insert(cat, Object::Dictionary(dictionary! {"AcroForm"=>form}));
        }
        d.objects.insert(*id, Object::Dictionary(page));
        let el = d.new_object_id();
        // Un élément écrit sur place, sous l'élément de la page.
        let span = dictionary! {"Type"=>"StructElem","S"=>"Span","P"=>el,"Pg"=>*id,"K"=>vec![Object::Dictionary(dictionary!{"Type"=>"MCR","MCID"=>0})],"ActualText"=>Object::string_literal(format!("DITSPAN{i}"))};
        d.objects.insert(el, Object::Dictionary(dictionary! {"Type"=>"StructElem","S"=>"P","P"=>root,"Pg"=>*id,"K"=>vec![0.into(), span.into()],"Alt"=>Object::string_literal(format!("DITPAGE{i}"))}));
        elements.push(el.into());
        nums.extend([(i as i64).into(), Object::Array(vec![el.into()])]);
    }
    let parents = dictionary! {"Nums"=>nums};
    let parents = if inline_tree { Object::Dictionary(parents) } else { d.add_object(parents).into() };
    d.objects.insert(root, Object::Dictionary(dictionary! {"Type"=>"StructTreeRoot","K"=>elements,"ParentTree"=>parents}));
    d.objects.insert(tree, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>3,"Kids"=>ids.iter().map(|i| (*i).into()).collect::<Vec<Object>>(),"Rotate"=>90,"CropBox"=>vec![0.into(),0.into(),300.into(),800.into()]}));
    let outlines = d.new_object_id();
    let item = d.add_object(dictionary! {"Title"=>Object::string_literal("Chapitre"),"Parent"=>outlines,"Dest"=>vec![ids[1].into(),"Fit".into()]});
    d.objects.insert(outlines, Object::Dictionary(dictionary! {"Type"=>"Outlines","First"=>item,"Last"=>item,"Count"=>1}));
    let c = d.get_dictionary_mut(cat).unwrap();
    for (k, v) in [("Type", Object::Name(b"Catalog".to_vec())), ("Pages", tree.into()), ("StructTreeRoot", root.into()), ("Outlines", outlines.into())] {
        c.set(k, v);
    }
    d.trailer.set("Root", cat);
    bytes(&mut d)
}

/// Pages « NEUF0 »…, de largeurs 401, 402…, avec une note et un lien chacune, balisées elles aussi.
fn source(n: i64) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let tree = d.new_object_id();
    let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Courier"});
    let kids: Vec<Object> = (0..n)
        .map(|i| {
            let c = d.add_object(Stream::new(dictionary! {}, format!("BT /F 20 Tf 40 400 Td (NEUF{i}) Tj ET").into_bytes()));
            let l = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Link","Rect"=>vec![10.into(),40.into(),90.into(),60.into()],"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("https://source.fr/")}});
            let note = note(&mut d, &format!("NOTENEUVE{i}"));
            // Même numéro de structure qu'une page gardée du document : il ne doit pas l'effacer.
            d.add_object(dictionary! {"Type"=>"Page","Parent"=>tree,"MediaBox"=>vec![0.into(),0.into(),(401 + i).into(),500.into()],"Contents"=>c,"StructParents"=>0,"Annots"=>vec![l.into(), note],"Resources"=>dictionary!{"Font"=>dictionary!{"F"=>font}}}).into()
        })
        .collect();
    d.objects.insert(tree, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>n,"Kids"=>kids}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>tree});
    d.trailer.set("Root", cat);
    bytes(&mut d)
}

/// Tout ce que contient le fichier, flux décompressés compris.
fn everything(b: &[u8]) -> String {
    let d = Document::load_mem(b).unwrap();
    d.objects.values().fold(String::new(), |mut all, o| {
        all += &format!("{o:?}");
        if let Object::Stream(s) = o {
            all += &String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone()));
        }
        all
    })
}

fn has(all: &str, word: &str) -> bool {
    let hex: String = word.bytes().map(|b| format!("{b:02X}")).collect();
    all.contains(word) || all.contains(&hex)
}

fn texts(doc: &PdfDocument) -> Vec<String> {
    doc.pages().iter().map(|p| eng::text_layer(&p).unwrap().iter().flatten().map(|w| w.t.as_str()).collect::<String>()).collect()
}

fn page_dict(d: &Document, page: usize) -> &Dictionary {
    d.get_dictionary(*d.get_pages().values().nth(page).unwrap()).unwrap()
}

#[test]
fn page_keeps_its_place_and_takes_new_content() {
    let pdfium = pdfium();
    let src = pdfium.load_pdf_from_byte_vec(source(2), None).unwrap();
    for inline_tree in [false, true] {
        let doc = pdfium.load_pdf_from_byte_vec(target(inline_tree), None).unwrap();
        let (out, map) = replace(&pdfium, &doc, &src, &[1], &[1], true).unwrap();
        assert_eq!(texts(&doc), ["ANCIEN0", "ANCIEN1", "ANCIEN2"], "le document d'origine n'est pas touché");
        assert_eq!(texts(&out), ["ANCIEN0", "NEUF1", "ANCIEN2"]);
        assert_eq!(map, vec![Some(0), Some(1), Some(2)]);
        // Taille et sens de la nouvelle page, sans le rognage ni la rotation du document.
        let size = |d: &PdfDocument, i: i32| d.pages().get(i).map(|p| (p.width().value.round(), p.height().value.round())).unwrap();
        assert_eq!((size(&out, 1), size(&out, 0)), ((402.0, 500.0), size(&doc, 0)));

        let b = out.save_to_bytes().unwrap();
        let d = Document::load_mem(&b).unwrap();
        let second = *d.get_pages().values().nth(1).unwrap();
        // Signet, lien venu de la page 1 et champ désignent toujours cette page.
        let first = |o: &Object| d.dereference(o).unwrap().1.as_array().unwrap()[0].as_reference().unwrap();
        let outlines = d.catalog().unwrap().get(b"Outlines").and_then(|o| o.as_reference()).unwrap();
        let item = d.get_dictionary(outlines).unwrap().get(b"First").and_then(|o| o.as_reference()).unwrap();
        assert_eq!(first(d.get_dictionary(item).unwrap().get(b"Dest").unwrap()), second);
        let annots = |i: usize| -> Vec<&Dictionary> { d.dereference(page_dict(&d, i).get(b"Annots").unwrap()).unwrap().1.as_array().unwrap().iter().map(|a| d.dereference(a).unwrap().1.as_dict().unwrap()).collect() };
        assert_eq!(first(annots(0)[0].get(b"Dest").unwrap()), second);
        let kinds: Vec<String> = annots(1).iter().map(|a| String::from_utf8_lossy(a.get(b"Subtype").unwrap().as_name().unwrap()).into_owned()).collect();
        assert_eq!(kinds, ["Link", "Widget", "Text", "Text"]);
        assert_eq!(annots(1)[3].get(b"P").and_then(|p| p.as_reference()).unwrap(), second);

        let all = everything(&b);
        for gone in ["ANCIEN1", "PRIVEANCIEN", "DITSPAN1", "DITPAGE1", "source.fr"] {
            assert!(!has(&all, gone), "« {gone} » est encore dans le fichier");
        }
        for kept in ["DITSPAN0", "DITPAGE0", "DITSPAN2", "DITPAGE2", "NOTEANCIENNE", "NOTENEUVE1", "Durand", "exemple.fr"] {
            assert!(has(&all, kept), "« {kept} » a disparu");
        }
        let root = d.catalog().unwrap().get(b"StructTreeRoot").and_then(|r| r.as_reference()).unwrap();
        let (_, tree) = d.dereference(d.get_dictionary(root).unwrap().get(b"ParentTree").unwrap()).unwrap();
        let nums = d.dereference(tree.as_dict().unwrap().get(b"Nums").unwrap()).unwrap().1.as_array().unwrap();
        assert_eq!(nums.iter().step_by(2).map(|n| n.as_i64().unwrap()).collect::<Vec<_>>(), [0, 2]);

        // Sans les anciens commentaires : liens et champs restent.
        let (out, _) = replace(&pdfium, &doc, &src, &[1], &[0], false).unwrap();
        let all = everything(&out.save_to_bytes().unwrap());
        assert!(!has(&all, "NOTEANCIENNE") && has(&all, "NOTENEUVE0") && has(&all, "Durand") && has(&all, "exemple.fr"));
    }
}

#[test]
fn counts_may_differ() {
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_byte_vec(target(false), None).unwrap();
    let src = pdfium.load_pdf_from_byte_vec(source(4), None).unwrap();
    // Plus de nouvelles pages : les suivantes sont insérées, dans l'ordre demandé.
    let (out, map) = replace(&pdfium, &doc, &src, &[0], &[2, 0, 3], true).unwrap();
    assert_eq!(texts(&out), ["NEUF2", "NEUF0", "NEUF3", "ANCIEN1", "ANCIEN2"]);
    assert_eq!(map, vec![Some(0), Some(3), Some(4)]);
    // Moins : les anciennes en trop sont supprimées, contenu et description compris.
    let (out, map) = replace(&pdfium, &doc, &src, &[2, 0], &[1], true).unwrap();
    assert_eq!(texts(&out), ["NEUF1", "ANCIEN1"]);
    assert_eq!(map, vec![Some(0), Some(1), None]);
    let all = everything(&out.save_to_bytes().unwrap());
    for gone in ["ANCIEN0", "ANCIEN2", "DITPAGE0", "DITPAGE2"] {
        assert!(!has(&all, gone), "« {gone} » est encore dans le fichier");
    }
    // Pages choisies séparées, tout le document, et la même page deux fois.
    let (out, map) = replace(&pdfium, &doc, &src, &[0, 2], &[0, 1, 2], true).unwrap();
    assert_eq!((texts(&out), map), (["NEUF0", "ANCIEN1", "NEUF1", "NEUF2"].map(String::from).to_vec(), vec![Some(0), Some(1), Some(2)]));
    let (out, _) = replace(&pdfium, &doc, &src, &[0, 1, 2], &[3], true).unwrap();
    assert_eq!(texts(&out), ["NEUF3"]);
    let (out, _) = replace(&pdfium, &doc, &src, &[1, 2], &[1, 1], true).unwrap();
    assert_eq!(texts(&out), ["ANCIEN0", "NEUF1", "NEUF1"]);

    for (old, new) in [(vec![], vec![0]), (vec![0], vec![]), (vec![3], vec![0]), (vec![0], vec![4]), (vec![0], vec![-1])] {
        assert!(replace(&pdfium, &doc, &src, &old, &new, true).is_err(), "{old:?} {new:?}");
    }
}

/// Vrais fichiers : l'image de la page remplacée est celle de la page d'origine.
#[test]
fn replaced_page_looks_like_its_source() {
    let pdfium = pdfium();
    let names = ["04-vectoriel-transparence.pdf", "07-tailles-mixtes-rotation.pdf", "06-scan-sans-texte.pdf", "14-police-integree.pdf", "05-cjk-non-embarque.pdf"];
    let (Some(form), Some(locked)) = (corpus("08-formulaire-acroform.pdf"), corpus("09-chiffre-aes256.pdf")) else { return eprintln!("corpus absent : test ignoré") };
    let doc = eng::open_typed(&pdfium, &form, None).unwrap();
    let picture = |d: &PdfDocument, i: i32| {
        let cfg = PdfRenderConfig::new().set_target_width(300).render_annotations(false).render_form_data(false);
        let page = d.pages().get(i).unwrap();
        let b = page.render_with_config(&cfg).unwrap();
        (b.width(), b.height(), b.as_raw_bytes())
    };
    for name in names {
        let src = eng::open_typed(&pdfium, &corpus(name).unwrap(), None).unwrap();
        for p in 0..src.pages().len().min(4) {
            let (out, _) = replace(&pdfium, &doc, &src, &[0], &[p], true).unwrap();
            let back = pdfium.load_pdf_from_byte_vec(out.save_to_bytes().unwrap(), None).unwrap();
            assert!(picture(&back, 0) == picture(&src, p), "{name}, page {}", p + 1);
        }
    }
    let src = eng::open_typed(&pdfium, &corpus(names[0]).unwrap(), None).unwrap();
    let l = eng::open_typed(&pdfium, &locked, Some("test1234")).unwrap();
    assert!(replace(&pdfium, &l, &src, &[0], &[0], true).err().unwrap().to_string().contains("replace_encrypted"));
}
