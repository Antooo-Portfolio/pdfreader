//! Phase 2, « Articles » : fils de lecture écrits, relus, modifiés ; fichiers abîmés.

use lopdf::{Document, Object, dictionary};
use pdfreader_engine as eng;
use pdfreader_engine::articles::{Article, Bead, shown, survey, write};

/// Trois pages de 400 × 600, tournées de 0, 90 et 180 degrés, recadrées.
fn paper() -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let pages = d.new_object_id();
    let kids: Vec<Object> = [0, 90, 180]
        .into_iter()
        .map(|r| {
            let boxed = |v: [i32; 4]| v.into_iter().map(Object::from).collect::<Vec<_>>();
            d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>boxed([0, 0, 400, 600]),"CropBox"=>boxed([50, 40, 380, 560]),"Rotate"=>r}).into()
        })
        .collect();
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>3,"Kids"=>kids}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", cat);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

fn frames(pdf: &[u8]) -> Vec<eng::Frame> {
    let pdfium = crate::common::pdfium();
    let doc = pdfium.load_pdf_from_byte_vec(pdf.to_vec(), None).unwrap();
    doc.pages().iter().map(|p| eng::Frame::of(&p)).collect()
}

fn read(pdf: &[u8]) -> Vec<Article> {
    let f = frames(pdf);
    shown(survey(pdf).unwrap().1, |p| f.get(p as usize).copied())
}

fn near(a: &[Bead], b: &[Bead]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.page == b.page && a.rect.iter().zip(b.rect).all(|(x, y)| (x - y).abs() < 0.01))
}

#[test]
fn articles_are_written_and_read_back() {
    let pdf = paper();
    let f = frames(&pdf);
    assert!(read(&pdf).is_empty());
    let beads = vec![
        Bead { page: 0, rect: [20.0, 200.0, 100.0, 250.0] },
        Bead { page: 0, rect: [150.0, 30.0, 100.0, 400.0] },
        Bead { page: 1, rect: [10.0, 20.0, 300.0, 100.0] },
        Bead { page: 2, rect: [40.0, 50.0, 60.0, 70.0] },
    ];
    let one = Article { title: "Été à la une".into(), author: "Rédaction".into(), beads: beads.clone(), ..Default::default() };
    let two = Article { title: "Brèves".into(), beads: vec![Bead { page: 0, rect: [5.0, 5.0, 50.0, 20.0] }], ..Default::default() };
    let out = write(&pdf, &[one, two], &f).unwrap();
    let list = read(&out);
    assert_eq!(list.iter().map(|a| (a.from, a.title.as_str(), a.author.as_str())).collect::<Vec<_>>(), [(Some(0), "Été à la une", "Rédaction"), (Some(1), "Brèves", "")]);
    assert!(near(&list[0].beads, &beads), "{:?}", list[0].beads);

    // Ce que la norme demande : boucle dans les deux sens, cadres cités par leur page, dans l'ordre de lecture.
    let d = Document::load_mem(&out).unwrap();
    let pages: Vec<_> = d.get_pages().into_values().collect();
    let on = |i: usize| d.get_dictionary(pages[i]).unwrap().get(b"B").unwrap().as_array().unwrap().len();
    assert_eq!((on(0), on(1), on(2)), (3, 1, 1));
    let at = |id, k: &[u8]| d.get_dictionary(id).unwrap().get(k).unwrap().as_reference().unwrap();
    let thread = d.catalog().unwrap().get(b"Threads").unwrap().as_array().unwrap()[0].as_reference().unwrap();
    let first = at(thread, b"F");
    let mut id = first;
    for _ in 0..4 {
        assert_eq!((at(at(id, b"N"), b"V"), at(id, b"T")), (id, thread));
        id = at(id, b"N");
    }
    assert_eq!(id, first);

    // Le premier est supprimé, le second renommé et agrandi : il garde son objet.
    let kept = d.catalog().unwrap().get(b"Threads").unwrap().as_array().unwrap()[1].as_reference().unwrap();
    let mut edited = list[1].clone();
    edited.title = "En bref".into();
    edited.beads.push(Bead { page: 1, rect: [1.0, 2.0, 30.0, 40.0] });
    let out = write(&out, &[edited.clone()], &f).unwrap();
    let again = read(&out);
    assert_eq!((again.len(), again[0].title.as_str()), (1, "En bref"));
    assert!(near(&again[0].beads, &edited.beads));
    let d = Document::load_mem(&out).unwrap();
    assert_eq!(d.catalog().unwrap().get(b"Threads").unwrap().as_array().unwrap()[0].as_reference().unwrap(), kept);
    assert!(d.get_dictionary(d.get_pages()[&3]).unwrap().get(b"B").is_err());

    // Plus aucun article : il n'en reste rien.
    let out = write(&out, &[], &f).unwrap();
    let d = Document::load_mem(&out).unwrap();
    assert!(d.catalog().unwrap().get(b"Threads").is_err());
    assert!(!d.objects.values().any(|o| o.as_dict().is_ok_and(|d| d.has_type(b"Bead") || d.has_type(b"Thread"))));

    let far = Article { beads: vec![Bead { page: 9, rect: [0.0, 0.0, 10.0, 10.0] }], ..Default::default() };
    assert_eq!(write(&pdf, &[far], &f).unwrap_err().to_string(), "bad_page");
}

/// Boucle qui ne revient pas au début, cadre sans page, fil sans cadre : lus sans se perdre.
#[test]
fn damaged_threads_do_not_loop() {
    let mut d = Document::load_mem(&paper()).unwrap();
    let page = d.get_pages()[&1];
    let (a, b, c) = (d.new_object_id(), d.new_object_id(), d.new_object_id());
    let rect = |x: i32| vec![Object::from(x + 100), 200.into(), x.into(), 100.into()];
    d.objects.insert(a, Object::Dictionary(dictionary! {"N"=>b,"P"=>page,"R"=>rect(60)}));
    d.objects.insert(b, Object::Dictionary(dictionary! {"N"=>c,"R"=>rect(60)}));
    d.objects.insert(c, Object::Dictionary(dictionary! {"N"=>b,"P"=>page,"R"=>rect(100)}));
    let list: Vec<Object> = vec![Object::Dictionary(dictionary! {"F"=>a}), Object::Dictionary(dictionary! {}), Object::Null];
    d.catalog_mut().unwrap().set("Threads", list);
    let mut pdf = Vec::new();
    d.save_to(&mut pdf).unwrap();
    let list = read(&pdf);
    assert_eq!(list.iter().map(|a| a.beads.len()).collect::<Vec<_>>(), [2, 0]);
    assert!(near(&list[0].beads, &[Bead { page: 0, rect: [10.0, 360.0, 100.0, 100.0] }, Bead { page: 0, rect: [50.0, 360.0, 100.0, 100.0] }]), "{list:?}");
}
