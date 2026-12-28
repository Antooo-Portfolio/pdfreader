//! Phase 2, « Champs de formulaire » : créer, placer, régler, dupliquer, ordonner, supprimer.

use lopdf::{Document, Object, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::fill::{self, Field, FieldInput};
use pdfreader_engine::formedit::{FieldKind, FieldProps, FormOp, edit, props};

use crate::common::{corpus, pdfium};

/// Page blanche de 400 × 600, pivotée de `rotate` degrés, recadrée de `crop`.
fn blank(rotate: i64, crop: bool) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let pages = d.new_object_id();
    let mut p = dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),400.into(),600.into()],"Rotate"=>rotate};
    if crop {
        p.set("CropBox", vec![Object::from(50), 40.into(), 380.into(), 560.into()]);
    }
    let pg = d.add_object(p);
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![pg.into()]}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", cat);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

/// Document en cours d'édition.
struct Form<'a> {
    pdfium: &'a Pdfium,
    doc: PdfDocument<'a>,
    unread: Vec<eng::barcode::Unread>,
}

impl<'a> Form<'a> {
    fn open(pdfium: &'a Pdfium, bytes: &[u8]) -> Self {
        Form { pdfium, doc: pdfium.load_pdf_from_byte_vec(bytes.to_vec(), None).unwrap(), unread: Vec::new() }
    }
    fn bytes(&self) -> Vec<u8> {
        self.doc.save_to_bytes().unwrap()
    }
    fn try_run(&mut self, op: &FormOp) -> Result<Vec<i32>, String> {
        let frame = eng::Frame::of(&self.doc.pages().get(0).unwrap());
        let (doc, sel, unread) = edit(self.pdfium, &self.bytes(), 0, &frame, op).map_err(|e| e.to_string())?;
        self.doc = doc;
        self.unread = unread;
        Ok(sel)
    }
    fn run(&mut self, op: FormOp) -> i32 {
        self.try_run(&op).unwrap_or_else(|e| panic!("{op:?} : {e}")).first().copied().unwrap_or(-1)
    }
    fn add(&mut self, field: FieldKind, rect: [f32; 4], base: &str) -> i32 {
        self.run(FormOp::Add { field, rect, base: base.into(), choice: "Option".into() })
    }
    fn fields(&self) -> Vec<Field> {
        fill::fields(&self.doc, &self.doc.pages().get(0).unwrap(), 0)
    }
    fn field(&self, index: i32) -> Field {
        self.fields().into_iter().find(|f| f.index == index).unwrap_or_else(|| panic!("champ {index} absent"))
    }
    fn set(&self, index: i32, v: FieldInput) {
        fill::set_field(&self.doc, &self.doc.pages().get(0).unwrap(), index, &v).unwrap();
    }
    fn type_in(&self, index: i32, v: &str) {
        self.set(index, FieldInput::Text { value: v.into() });
    }
    fn props(&self, index: i32) -> FieldProps {
        props(&self.bytes(), 0, index).unwrap().unwrap()
    }
    fn update(&mut self, index: i32, f: impl FnOnce(&mut FieldProps)) -> Result<Vec<i32>, String> {
        let mut p = self.props(index);
        f(&mut p);
        self.try_run(&FormOp::Update { index, props: p })
    }
    /// Pixels foncés (texte, coche) dans un cadre de la page affichée ; le contour gris est exclu.
    fn ink(&self, [x, y, w, h]: [f32; 4]) -> usize {
        let t = eng::render_page(&self.doc.pages().get(0).unwrap(), 2.0).unwrap();
        let mut n = 0;
        for py in ((y * 2.0) as i32).max(0)..(((y + h) * 2.0) as i32).min(t.height) {
            for px in ((x * 2.0) as i32).max(0)..(((x + w) * 2.0) as i32).min(t.width) {
                let i = ((py * t.width + px) * 4) as usize;
                n += (t.rgba[i] < 70 && t.rgba[i + 1] < 70 && t.rgba[i + 2] < 70) as usize;
            }
        }
        n
    }
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.6)
}

#[test]
fn create_fill_and_reload_every_kind() {
    let pdfium = pdfium();
    let mut f = Form::open(&pdfium, &blank(0, false));
    let name = f.add(FieldKind::Text, [40.0, 40.0, 200.0, 20.0], "Texte");
    let check = f.add(FieldKind::Checkbox, [40.0, 80.0, 14.0, 14.0], "Case");
    let radio = f.add(FieldKind::Radio, [40.0, 110.0, 14.0, 14.0], "Choix");
    let combo = f.add(FieldKind::Combo, [40.0, 160.0, 150.0, 20.0], "Liste");
    let list = f.add(FieldKind::List, [40.0, 200.0, 150.0, 60.0], "Liste");
    let sign = f.add(FieldKind::Signature, [40.0, 280.0, 150.0, 40.0], "Signature");
    let kinds: Vec<_> = f.fields().iter().map(|x| (x.kind, x.name.clone())).collect();
    let want = [("text", "Texte 1"), ("checkbox", "Case 1"), ("radio", "Choix 1"), ("combo", "Liste 1"), ("list", "Liste 2"), ("signature", "Signature 1")];
    assert_eq!(kinds, want.map(|(k, n)| (k, n.to_string())));
    assert!(near(f.field(name).rect, [40.0, 40.0, 200.0, 20.0]), "{:?}", f.field(name).rect);
    assert!(f.ink([40.0, 205.0, 100.0, 40.0]) > 40, "les choix de la liste sont dessinés");

    // Deuxième bouton du même groupe.
    let radio2 = f.run(FormOp::Duplicate { index: radio });
    assert_eq!(radio2, radio + 1);
    let (a, b) = (f.field(radio), f.field(radio2));
    assert_eq!((a.name.as_str(), a.export_value.as_str(), b.name.as_str(), b.export_value.as_str()), ("Choix 1", "Option 1", "Choix 1", "Option 2"));
    // Les rangs suivants ont avancé d'un cran.
    let (combo, list, sign) = (combo + 1, list + 1, sign + 1);

    f.type_in(name, "Élodie Martin");
    f.set(check, FieldInput::Checked { checked: true });
    f.set(radio2, FieldInput::Checked { checked: true });
    f.set(combo, FieldInput::Choice { index: 1 });
    f.set(list, FieldInput::Choice { index: 2 });
    assert!(f.ink([42.0, 42.0, 196.0, 16.0]) > 100, "texte dessiné");
    assert!(f.ink([40.0, 80.0, 14.0, 14.0]) > 15, "coche dessinée");

    // Enregistré, relu : tout est là.
    let g = Form::open(&pdfium, &f.bytes());
    assert_eq!(g.field(name).value, "Élodie Martin");
    assert!(g.field(check).checked && g.field(radio2).checked && !g.field(radio).checked);
    assert_eq!((g.field(combo).value.as_str(), g.field(list).value.as_str()), ("Option 2", "Option 3"));
    assert_eq!(g.field(sign).kind, "signature");
    if let Ok(p) = std::env::var("PDFREADER_FORM_OUT") {
        std::fs::write(p, g.bytes()).unwrap();
    }
}

#[test]
fn settings_are_written_and_kept() {
    let pdfium = pdfium();
    let mut f = Form::open(&pdfium, &blank(0, false));
    let a = f.add(FieldKind::Text, [40.0, 40.0, 200.0, 20.0], "Texte");
    let b = f.add(FieldKind::Combo, [40.0, 100.0, 200.0, 20.0], "Liste");
    f.type_in(a, "gauche");
    let left = f.ink([42.0, 42.0, 60.0, 16.0]);
    f.update(a, |p| {
        p.name = "Nom de famille".into();
        p.label = "Votre nom — tel qu'à l'état civil".into();
        (p.required, p.max_len, p.font_size, p.align) = (true, 20, 11.0, 2);
    })
    .unwrap();
    let x = f.field(a);
    assert_eq!((x.name.as_str(), x.label.as_str(), x.required, x.value.as_str()), ("Nom de famille", "Votre nom — tel qu'à l'état civil", true, "gauche"));
    assert_eq!(x.font_size, 11.0);
    let p = f.props(a);
    assert_eq!((p.max_len, p.align, p.border), (20, 2, true));
    // La valeur est redessinée à droite.
    assert!(left > 50 && f.ink([42.0, 42.0, 60.0, 16.0]) == 0 && f.ink([180.0, 42.0, 58.0, 16.0]) > 50, "aligné à droite");
    // Lecture seule : la valeur reste, la saisie est refusée, un nouvel agrandissement la redessine.
    f.update(a, |p| p.read_only = true).unwrap();
    assert!(fill::set_field(&f.doc, &f.doc.pages().get(0).unwrap(), a, &FieldInput::Text { value: "x".into() }).is_err());
    f.run(FormOp::Place { items: vec![(a, [40.0, 30.0, 300.0, 40.0])] });
    assert_eq!((f.field(a).value.as_str(), f.field(a).read_only), ("gauche", true));
    assert!(f.ink([280.0, 32.0, 58.0, 36.0]) > 50);

    // Choix d'une liste : valeur gardée si elle est encore proposée, effacée sinon.
    f.update(b, |p| p.options = vec!["Été".into(), "Hiver".into(), " ".into()]).unwrap();
    assert_eq!(f.field(b).options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Été", "Hiver"]);
    f.set(b, FieldInput::Choice { index: 1 });
    f.update(b, |p| p.options = vec!["Hiver".into(), "Automne".into()]).unwrap();
    assert_eq!(f.field(b).value, "Hiver");
    f.update(b, |p| p.options = vec!["Printemps".into()]).unwrap();
    assert_eq!(f.field(b).value, "");

    // Refus : nom pris, vide, à niveaux ; cases régulières sans limite.
    for (name, why) in [("Liste 1", "name_taken"), ("  ", "bad_name"), ("a.b", "bad_name")] {
        assert_eq!(f.update(a, |p| p.name = name.into()).unwrap_err(), why);
    }
    assert_eq!(f.update(a, |p| (p.comb, p.max_len) = (true, 0)).unwrap_err(), "bad_comb");
    assert_eq!(f.field(a).name, "Nom de famille");
    // Sans contour.
    f.update(b, |p| p.border = false).unwrap();
    assert!(!f.props(b).border);
}

#[test]
fn export_values_accept_accents() {
    let pdfium = pdfium();
    let mut f = Form::open(&pdfium, &blank(0, false));
    let a = f.add(FieldKind::Radio, [40.0, 40.0, 16.0, 16.0], "Niveau");
    let b = f.run(FormOp::Duplicate { index: a });
    f.set(a, FieldInput::Checked { checked: true });
    f.update(a, |p| p.export = "Élevé (n° 1)".into()).unwrap();
    assert_eq!(f.props(a).export, "Élevé (n° 1)");
    assert_eq!(f.field(a).export_value, "Élevé (n° 1)");
    assert!(f.field(a).checked, "le choix fait reste coché");
    f.set(b, FieldInput::Checked { checked: true });
    assert!(f.field(b).checked && !f.field(a).checked);
    f.set(a, FieldInput::Checked { checked: true });
    assert!(f.field(a).checked && !f.field(b).checked);
    assert_eq!(f.update(b, |p| p.export = "Élevé (n° 1)".into()).unwrap_err(), "export_taken");
    assert_eq!(f.update(b, |p| p.export = "Off".into()).unwrap_err(), "bad_export");
    assert_eq!(f.update(b, |p| p.export = "日本".into()).unwrap_err(), "bad_export");
    let c = f.run(FormOp::Duplicate { index: a });
    assert_eq!(f.field(c).export_value, "Élevé (n° 1) 1");
}

#[test]
fn rotated_and_cropped_pages() {
    let pdfium = pdfium();
    for rot in [0, 90, 180, 270] {
        let mut f = Form::open(&pdfium, &blank(rot, true));
        let r = [30.0, 50.0, 160.0, 24.0];
        let i = f.add(FieldKind::Text, r, "Texte");
        assert!(near(f.field(i).rect, r), "{rot}° : {:?}", f.field(i).rect);
        f.type_in(i, "Droit");
        // Le texte est horizontal à l'écran : tout au début du champ, rien à la fin.
        assert!(f.ink([32.0, 52.0, 50.0, 20.0]) > 40 && f.ink([110.0, 52.0, 76.0, 20.0]) == 0, "{rot}° : texte droit");
        let c = f.add(FieldKind::Checkbox, [30.0, 100.0, 20.0, 20.0], "Case");
        f.set(c, FieldInput::Checked { checked: true });
        // La branche longue de la coche monte vers la droite.
        assert!(f.ink([41.0, 101.0, 8.0, 8.0]) > f.ink([31.0, 101.0, 8.0, 8.0]) + 5, "{rot}° : coche droite");
        // Déplacé puis agrandi, copie en dessous.
        f.run(FormOp::Place { items: vec![(i, [60.0, 150.0, 200.0, 30.0]), (c, [60.0, 200.0, 30.0, 30.0])] });
        assert!(near(f.field(i).rect, [60.0, 150.0, 200.0, 30.0]) && near(f.field(c).rect, [60.0, 200.0, 30.0, 30.0]));
        assert_eq!(f.field(i).value, "Droit");
        assert!(f.ink([62.0, 152.0, 80.0, 26.0]) > 40, "{rot}° : redessiné");
        let d = f.run(FormOp::Duplicate { index: i });
        assert!(near(f.field(d).rect, [60.0, 186.0, 200.0, 30.0]), "{rot}° : {:?}", f.field(d).rect);
        assert_eq!((f.field(d).name.as_str(), f.field(d).value.as_str()), ("Texte 2", ""));
        // Tenu dans la page.
        f.run(FormOp::Place { items: vec![(d, [-50.0, 9000.0, 100.0, 20.0])] });
        let (x, page) = (f.field(d).rect, f.doc.pages().get(0).unwrap());
        assert!(x[0].abs() < 0.6 && (x[1] + x[3] - page.height().value).abs() < 0.6, "{rot}° : {x:?}");
    }
}

#[test]
fn order_and_delete() {
    let pdfium = pdfium();
    let mut f = Form::open(&pdfium, &blank(0, false));
    for (i, base) in ["A", "B", "C"].iter().enumerate() {
        f.add(FieldKind::Text, [40.0, 40.0 + 40.0 * i as f32, 100.0, 20.0], base);
    }
    let r = f.add(FieldKind::Radio, [40.0, 200.0, 14.0, 14.0], "Choix");
    f.run(FormOp::Duplicate { index: r });
    f.type_in(1, "deux");
    let names = |f: &Form| f.fields().iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    f.run(FormOp::Order { indexes: vec![2, 0, 1, 4, 3] });
    assert_eq!(names(&f), ["C 1", "A 1", "B 1", "Choix 1", "Choix 1"]);
    assert_eq!(f.field(2).value, "deux");
    assert_eq!(f.try_run(&FormOp::Order { indexes: vec![0, 1] }).unwrap_err(), "field_not_found");
    // Un seul bouton du groupe, puis le dernier : le groupe disparaît.
    f.set(3, FieldInput::Checked { checked: true });
    f.run(FormOp::Delete { indexes: vec![3] });
    assert_eq!(names(&f), ["C 1", "A 1", "B 1", "Choix 1"]);
    assert!(!f.field(3).checked);
    f.run(FormOp::Delete { indexes: vec![3, 1] });
    assert_eq!(names(&f), ["C 1", "B 1"]);
    let raw = Document::load_mem(&f.bytes()).unwrap();
    let left = raw.objects.values().filter(|o| o.as_dict().is_ok_and(|d| d.has(b"FT"))).count();
    assert_eq!(left, 2, "les champs supprimés quittent le fichier");
    f.run(FormOp::Delete { indexes: vec![0, 1] });
    assert!(f.fields().is_empty());
}

/// Formulaire d'un autre logiciel : modifié sans perdre valeurs, choix ni apparence des autres champs.
#[test]
fn existing_form_is_edited() {
    let Some(src) = corpus("08-formulaire-acroform.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = pdfium();
    let mut f = Form::open(&pdfium, &std::fs::read(src).unwrap());
    let before = f.fields();
    let at = |f: &Form, n: &str| f.fields().iter().find(|x| x.name == n).unwrap().index;
    f.type_in(at(&f, "nom"), "Élodie");
    let pays = at(&f, "pays");
    f.set(pays, FieldInput::Choice { index: 2 });
    let r = f.field(pays).rect;
    f.run(FormOp::Place { items: vec![(pays, [r[0], r[1] + 4.0, r[2] + 30.0, r[3] + 6.0])] });
    assert_eq!(f.field(pays).value, "Suisse");
    assert!(f.ink([r[0], r[1] + 4.0, r[2], r[3] + 6.0]) > 40, "valeur redessinée");
    let nom = at(&f, "nom");
    f.update(nom, |p| (p.name, p.align) = ("identite".into(), 1)).unwrap();
    assert_eq!(f.field(nom).value, "Élodie");
    let radio = f.fields().iter().find(|x| x.kind == "radio").unwrap().index;
    let copy = f.run(FormOp::Duplicate { index: radio });
    assert_eq!(f.field(copy).name, "formule");
    f.set(copy, FieldInput::Checked { checked: true });
    assert!(f.field(copy).checked && f.fields().iter().filter(|x| x.kind == "radio" && x.checked).count() == 1);
    let added = f.add(FieldKind::Text, [60.0, 700.0, 100.0, 20.0], "nom");
    assert_eq!(f.field(added).name, "nom 1");
    assert_eq!(f.fields().len(), before.len() + 2);
}

/// Formulaire écrit à la main : noms à niveaux, ordre de calcul, champ signé, XFA facultatif.
fn nested(xfa: bool) -> Vec<u8> {
    let mut d = Document::load_mem(&blank(0, false)).unwrap();
    let page = d.get_pages()[&1];
    let parent = d.new_object_id();
    let widget = |t: &str, y: i64| dictionary! {"Type"=>"Annot","Subtype"=>"Widget","T"=>Object::string_literal(t),"P"=>page,"F"=>4,"Rect"=>vec![40.into(),y.into(),200.into(),(y+20).into()]};
    let mut city = widget("ville", 500);
    city.set("Parent", parent);
    city.set("FT", "Tx");
    let city = d.add_object(city);
    let mut sig = widget("signe", 300);
    sig.set("FT", "Sig");
    sig.set("V", dictionary! {"Type"=>"Sig","Filter"=>"Adobe.PPKLite"});
    let sig = d.add_object(sig);
    d.objects.insert(parent, Object::Dictionary(dictionary! {"T"=>Object::string_literal("adresse"),"Kids"=>vec![city.into()]}));
    let mut form = dictionary! {"Fields"=>vec![parent.into(), sig.into()],"CO"=>vec![city.into()]};
    if xfa {
        form.set("XFA", Object::string_literal("<xdp/>"));
    }
    d.catalog_mut().unwrap().set("AcroForm", form);
    d.get_dictionary_mut(page).unwrap().set("Annots", vec![Object::Reference(city), sig.into()]);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

#[test]
fn nested_names_signed_fields_and_refusals() {
    let pdfium = pdfium();
    let mut f = Form::open(&pdfium, &nested(false));
    assert_eq!(f.props(0).name, "adresse.ville");
    // Le début du nom est partagé : seule la fin change.
    assert_eq!(f.update(0, |p| p.name = "rue.ville".into()).unwrap_err(), "bad_name");
    f.update(0, |p| p.name = "adresse.commune".into()).unwrap();
    assert_eq!(f.field(0).name, "adresse.commune");
    // Champ signé : ni déplacé, ni supprimé.
    for op in [FormOp::Delete { indexes: vec![1] }, FormOp::Place { items: vec![(1, [10.0, 10.0, 50.0, 20.0])] }] {
        assert_eq!(f.try_run(&op).unwrap_err(), "signed_field");
    }
    assert_eq!(f.try_run(&FormOp::Delete { indexes: vec![7] }).unwrap_err(), "field_not_found");
    // Dernier enfant supprimé : le parent et l'ordre de calcul ne le citent plus.
    f.run(FormOp::Delete { indexes: vec![0] });
    let d = Document::load_mem(&f.bytes()).unwrap();
    let form = d.catalog().unwrap().get(b"AcroForm").and_then(|o| d.dereference(o)).unwrap().1.as_dict().unwrap().clone();
    let len = |k: &[u8]| form.get(k).and_then(|o| d.dereference(o)).map(|(_, o)| o.as_array().unwrap().len()).unwrap_or(0);
    assert_eq!((len(b"Fields"), len(b"CO")), (1, 0));

    let mut x = Form::open(&pdfium, &nested(true));
    assert_eq!(x.try_run(&FormOp::Delete { indexes: vec![0] }).unwrap_err(), "xfa");
}

/// Saisie avec ses suites (calculs, codes-barres redessinés), comme le fait l'application.
fn type_through(f: &Form, index: i32, input: FieldInput) -> eng::formcalc::Outcome {
    let old = f.field(index).value;
    f.set(index, input);
    let mut out = eng::formcalc::after_change(&f.doc, 0, index, &old, true).unwrap();
    let styles = eng::barcode::styles(&f.bytes()).unwrap();
    for c in &out.barcodes {
        if let Some(problem) = eng::barcode::redraw(&f.doc, c, &styles[&c.name]).unwrap() {
            out.unread.push(eng::barcode::Unread { name: c.name.clone(), problem });
        }
    }
    out
}

/// Codes-barres : contenu des autres champs ou texte fixe, dessin refait à chaque saisie, réglages, copie,
/// champ renommé, page tournée. BARCODE_DIR : images à faire relire par un autre logiciel.
#[test]
fn barcodes_follow_the_other_fields() {
    use eng::barcode::{Problem, Symbology};
    let pdfium = pdfium();
    for (rotate, kind) in [(0, Symbology::Qr), (90, Symbology::Pdf417), (180, Symbology::DataMatrix), (270, Symbology::Pdf417)] {
        let mut f = Form::open(&pdfium, &blank(rotate, true));
        let name = f.add(FieldKind::Text, [30.0, 30.0, 150.0, 20.0], "Nom");
        let combo = f.add(FieldKind::Combo, [30.0, 60.0, 150.0, 20.0], "Ville");
        f.add(FieldKind::Signature, [30.0, 90.0, 100.0, 20.0], "Signature");
        type_through(&f, name, FieldInput::Text { value: "Élodie".into() });
        let area = [30.0, 130.0, 200.0, 80.0];
        let code = f.add(FieldKind::Barcode, area, "Code");
        let p = f.props(code).barcode.unwrap();
        assert_eq!((p.fields.join(","), p.available.join(","), p.names, p.foreign), ("Nom 1,Ville 1".into(), "Nom 1,Ville 1".into(), true, false));
        assert_eq!((f.field(code).kind, f.field(code).value.as_str(), f.field(code).read_only), ("barcode", "Nom 1\tVille 1\nÉlodie\t", true));
        f.update(code, |p| p.barcode.as_mut().unwrap().symbology = kind).unwrap();
        assert!(f.ink(area) > 2000);

        // Une saisie : même dessin que si le document avait été relu et le code refait.
        let out = type_through(&f, combo, FieldInput::Choice { index: 1 });
        assert_eq!((out.barcodes.len(), out.changed_pages.len(), out.unread.len()), (1, 1, 0));
        assert_eq!(f.field(code).value, "Nom 1\tVille 1\nÉlodie\tOption 2");
        let shot = |f: &Form| eng::render_page(&f.doc.pages().get(0).unwrap(), 2.0).unwrap();
        let typed = shot(&f);
        if let Ok(dir) = std::env::var("BARCODE_DIR") {
            let t = eng::render_page(&f.doc.pages().get(0).unwrap(), 4.0).unwrap();
            image::RgbaImage::from_raw(t.width as u32, t.height as u32, t.rgba).unwrap().save(format!("{dir}/{rotate}.png")).unwrap();
        }
        f.update(code, |p| p.label = "Résumé".into()).unwrap();
        let again = shot(&f);
        let diff = typed.rgba.iter().zip(&again.rgba).filter(|(a, b)| a.abs_diff(**b) > 40).count();
        assert!(diff < 40, "{rotate} : {diff} différences");

        // Champ renommé, supprimé : le code suit.
        f.update(name, |p| p.name = "Prénom \"usuel\"".into()).unwrap();
        assert_eq!(f.props(code).barcode.unwrap().fields[0], "Prénom \"usuel\"");
        assert!(f.field(code).value.starts_with("Prénom \"usuel\"\tVille 1\n"));
        // La copie est indépendante.
        let copy = f.run(FormOp::Duplicate { index: code });
        f.update(copy, |p| p.barcode.as_mut().unwrap().names = false).unwrap();
        assert_eq!((f.field(copy).value.as_str(), f.field(code).value.lines().count()), ("Élodie\tOption 2", 2));
        type_through(&f, name, FieldInput::Text { value: "Zoé".into() });
        assert_eq!(f.field(copy).value, "Zoé\tOption 2");
        f.update(copy, |p| p.barcode.as_mut().unwrap().fixed = Some("https://exemple.test/a".into())).unwrap();
        assert_eq!(type_through(&f, name, FieldInput::Text { value: "Ana".into() }).barcodes.len(), 1);
        assert_eq!(f.field(copy).value, "https://exemple.test/a");
        assert_eq!(f.props(copy).barcode.unwrap().fixed.as_deref(), Some("https://exemple.test/a"));

        // Trop petit, puis trop long.
        f.run(FormOp::Place { items: vec![(code, [30.0, 130.0, 12.0, 12.0])] });
        assert_eq!(f.unread.iter().map(|u| u.problem).collect::<Vec<_>>(), [Problem::Small]);
        f.update(copy, |p| p.barcode.as_mut().unwrap().fixed = Some("é".repeat(3000))).unwrap();
        assert_eq!(f.unread[0].problem, Problem::TooLong);
        f.run(FormOp::Delete { indexes: vec![name] });
        assert_eq!(f.field(code - 1).value, "Ville 1\nOption 2");
    }
    // Le script écrit donne le même résultat une fois exécuté, comme dans un autre lecteur.
    let mut f = Form::open(&pdfium, &blank(0, false));
    let a = f.add(FieldKind::Text, [30.0, 30.0, 150.0, 40.0], "A");
    f.update(a, |p| p.multiline = true).unwrap();
    let code = f.add(FieldKind::Barcode, [30.0, 130.0, 90.0, 90.0], "Code");
    type_through(&f, a, FieldInput::Text { value: "un\r\ndeux".into() });
    let script = eng::formcalc::collect(&f.doc).into_iter().find(|s| s.index == code).unwrap().calculate;
    let (value, _) = eng::formcalc::run_script_for_test(&script, &[("A 1", "un\r\ndeux")]).unwrap();
    assert_eq!((value.as_str(), f.field(code).value.as_str()), ("A 1\nun deux", "A 1\nun deux"));
}
