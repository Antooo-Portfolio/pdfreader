//! Processus moteur : seul propriétaire de PDFium. Lancé par l'application avec `--engine-host`,
//! il lit les demandes sur son entrée standard et répond sur sa sortie standard. S'il plante sur un
//! PDF malformé (ou s'il se bloque), seule cette copie s'arrête : l'application le relance et
//! rouvre les documents.

use std::collections::HashMap;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::SystemTime;

use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use serde::Serialize;
use serde_json::Value;

use crate::protocol::{AnnotOp, Answer, AttachmentSource, CertOp, Created, DocInfo, DocOp, Envelope, LayerOp, NewContent, OpenResult, OcrOp, ScanOp, PageOp, PageTextOp, Request, SaveResult, SignRequest, StampOp, TextEditOp, OfficeStep, read_frame, write_frame};

/// Commentaire créé (s'il y en a un) et liste à jour des commentaires de la page.
#[derive(Debug, Serialize)]
struct AnnotResult {
    id: Option<String>,
    annots: Vec<eng::annotations::Annot>,
}

/// Résultat d'une saisie : champs à jour de la page, et effets des scripts du formulaire.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SetFieldResult {
    fields: Vec<eng::fill::Field>,
    outcome: eng::formcalc::Outcome,
}

struct Entry {
    doc: PdfDocument<'static>,
    path: PathBuf,
    password: Option<String>,
    /// Protection par certificat ; `password` est alors celui de la copie de travail.
    seal: Option<eng::pubsec::Seal>,
    mtime: Option<SystemTime>,
    generation: u32,
    fingerprint: String,
    /// Signets modifiés, écrits au prochain enregistrement (PDFium ne sait pas les écrire).
    outline: Option<Vec<eng::outline::OutlineItem>>,
    /// Le formulaire porte-t-il des scripts (calcul, validation) ? Lu à la première saisie.
    form_scripts: Option<bool>,
    /// Aspect des champs code-barres, lu au premier qui change.
    barcodes: Option<HashMap<String, eng::barcode::Style>>,
    /// États précédents (et suivants) des opérations sur les pages, pour annuler et rétablir.
    undo: Vec<PageState>,
    redo: Vec<PageState>,
    /// Des pages ont été supprimées : le prochain enregistrement réécrit tout le fichier, pour
    /// qu'elles n'y restent pas (un enregistrement incrémental garde l'ancienne version en tête).
    full_save: bool,
    /// Un fichier joint a été supprimé : son contenu ne doit pas rester dans le fichier enregistré.
    scrub: bool,
    /// Polices TrueType intégrées pour le texte ajouté dans les pages (une fois chacune).
    fonts: eng::pagetext::FontCache,
    /// Pages numérisées étudiées, pas encore écrites, et la génération du document qu'elles décrivent.
    scans: (u32, Vec<eng::scans::ScanFix>),
    /// Modifié depuis l'ouverture : le fichier sur le disque ne dit plus ce qu'est le document.
    edited: bool,
    layers: LayerState,
}

/// Affichage des calques choisi par l'utilisateur. Rien n'en va dans le fichier.
#[derive(Default)]
struct LayerState {
    /// Calques lus, et la génération du document qu'ils décrivent.
    list: Option<(u32, eng::layerview::Layers)>,
    choices: eng::layerview::Choices,
    /// Articles (fils de lecture), lus en même temps que les calques.
    articles: Vec<eng::articles::Article>,
    /// Copie à dessiner à la place du document (absente : le document lui-même convient).
    view: Option<PdfDocument<'static>>,
    /// L'affichage ne se remet à jour après une modification que si le panneau a servi.
    used: bool,
    stale: bool,
    /// Pages à redessiner, pas encore dit à l'interface.
    redraw: bool,
}

impl LayerState {
    /// Les choix restent quand le document est enregistré puis relu.
    fn carried(&self) -> Self {
        LayerState { list: self.list.clone(), choices: self.choices.clone(), articles: self.articles.clone(), view: None, used: self.used, stale: true, redraw: self.redraw }
    }
}

/// Copie complète du document en mémoire, avec ses signets en attente.
struct PageState {
    bytes: Vec<u8>,
    outline: Option<Vec<eng::outline::OutlineItem>>,
}

/// Annuler les opérations sur les pages : au plus 20 états, 512 Mo en tout ; pas d'annulation pour
/// un fichier de plus de 128 Mo (chaque état en est une copie complète).
const UNDO_STATES: usize = 20;
const UNDO_TOTAL: usize = 512 << 20;
const UNDO_FILE_MAX: u64 = 128 << 20;
/// Au-delà, le texte n'est modifié que ligne par ligne : la page n'est plus relue en mémoire.
const REFLOW_FILE_MAX: u64 = 512 << 20;

/// Résultat d'une opération sur les pages : document à jour, correspondance des anciens index vers
/// les nouveaux (absente après annuler / rétablir), possibilités d'annuler et de rétablir.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PagesResult {
    info: DocInfo,
    map: Option<eng::pages::PageMap>,
    can_undo: bool,
    can_redo: bool,
}

/// Impression en cours (une seule à la fois).
struct ActivePrint {
    id: u64,
    doc: u32,
    job: eng::print_win::PrintJob,
    next: usize,
    vector: bool,
    cancelled: bool,
}

/// Export vers Word, Excel ou PowerPoint en cours : copie du document (champs fondus dans les pages, calques masqués retirés)
/// et ce qui en a déjà été lu.
struct OfficeJob {
    doc: u32,
    copy: PdfDocument<'static>,
    export: eng::word::Export,
    title: String,
    target: PathBuf,
    sheets: Option<eng::xlsx::SheetOptions>,
    slides: Option<eng::pptx::SlideOptions>,
}

/// Sortie vers l'application. Une écriture qui échoue veut dire que l'application est partie :
/// le moteur s'arrête.
struct Out(BufWriter<std::io::Stdout>);

impl Out {
    fn send(&mut self, answer: Answer, data: &[u8]) {
        if write_frame(&mut self.0, &answer, data).is_err() {
            std::process::exit(0);
        }
    }
    fn reply<T: Serialize>(&mut self, id: u64, r: Result<T, String>) {
        self.reply_with(id, r.map(|v| (v, Vec::new())));
    }
    fn reply_with<T: Serialize>(&mut self, id: u64, r: Result<(T, Vec<u8>), String>) {
        match r {
            Ok((v, data)) => match serde_json::to_value(v) {
                Ok(value) => self.send(Answer::Ok { id, value }, &data),
                Err(e) => self.send(Answer::Err { id, error: Value::String(e.to_string()) }, &[]),
            },
            Err(e) => self.send(Answer::Err { id, error: Value::String(e) }, &[]),
        }
    }
}

/// Point d'entrée du processus moteur. `lib_dir` : dossier qui contient pdfium.dll.
pub fn main(lib_dir: PathBuf) {
    quiet_crashes();
    // Lecture des demandes sur un fil à part : la boucle principale peut ainsi intercaler les pages
    // d'une impression entre les demandes.
    let (tx, rx) = mpsc::channel::<(Envelope, Vec<u8>)>();
    std::thread::Builder::new()
        .name("lecture-demandes".into())
        .spawn(move || {
            let mut input = BufReader::new(std::io::stdin().lock());
            while let Ok(Some(frame)) = read_frame::<Envelope>(&mut input) {
                if tx.send(frame).is_err() {
                    break;
                }
            }
            // Fin du flux : l'application est fermée (ou a abandonné ce moteur).
        })
        .expect("fil de lecture");
    let mut out = Out(BufWriter::new(std::io::stdout()));

    let pdfium: &'static Pdfium = match eng::load_pdfium(&lib_dir) {
        Ok(p) => Box::leak(Box::new(p)),
        Err(e) => {
            eprintln!("PDFium introuvable : {e:#}");
            // On répond en erreur à tout, pour que l'interface l'affiche au lieu de rester bloquée.
            for (env, _) in rx {
                out.reply::<()>(env.id, Err("Le moteur PDF n'a pas pu démarrer (pdfium.dll introuvable).".into()));
            }
            return;
        }
    };
    let mut docs: HashMap<u32, Entry> = HashMap::new();
    let mut printing: Option<ActivePrint> = None;
    let mut export: Option<OfficeJob> = None;
    let mut finding: Option<(PathBuf, PdfDocument)> = None;

    loop {
        // Les demandes passent toujours avant l'impression : l'affichage reste fluide.
        let frame = if printing.is_some() {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };
        let Some((Envelope { id, req }, data)) = frame else {
            print_next_page(pdfium, &mut printing, &mut docs, &mut out);
            continue;
        };
        if req.edits()
            && let Some(e) = req.doc().and_then(|d| docs.get_mut(&d))
        {
            e.edited = true;
            e.layers.stale = true;
        }
        match req {
            Request::Print { doc, opts } => {
                if printing.is_some() {
                    out.reply::<()>(id, Err("print_busy".into()));
                    continue;
                }
                match start_print(&docs, doc, opts) {
                    Ok((job, vector)) => printing = Some(ActivePrint { id, doc, job, next: 0, vector, cancelled: false }),
                    Err(e) => out.reply::<()>(id, Err(e)),
                }
            }
            Request::CancelPrint => {
                if let Some(p) = printing.as_mut() {
                    p.cancelled = true;
                }
                out.reply(id, Ok(()));
            }
            Request::Snapshot { doc, target } => {
                let r = get(&docs, doc).and_then(|e| {
                    match &e.seal {
                        None => eng::save(&e.doc, &target, true),
                        Some(seal) => e.doc.save_to_bytes().map_err(|e| anyhow::anyhow!("{e:?}")).and_then(|b| seal.close(&b)).and_then(|b| write_bytes(&target, &b)),
                    }
                    .map_err(|e| e.to_string())?;
                    if let Some(items) = &e.outline {
                        let _ = eng::outline::write(&target, items, &frames(&e.doc));
                    }
                    Ok(std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0))
                });
                out.reply(id, r);
            }
            Request::ChangedOnDisk { doc } => {
                out.reply(id, get(&docs, doc).map(|e| eng::file_mtime(&e.path) != e.mtime));
            }
            Request::Reload { doc } => {
                let r = (|| {
                    let e = get(&docs, doc)?;
                    let (path, generation) = (e.path.clone(), e.generation + 1);
                    let (fresh, password, seal) = load(pdfium, &path, e.password.as_deref(), None, e.seal.as_ref()).map_err(|e| e.to_string())?;
                    let fingerprint = eng::fingerprint(&path).map_err(|e| e.to_string())?;
                    let entry = Entry { doc: fresh, mtime: eng::file_mtime(&path), path, password, seal, generation, fingerprint, outline: None, form_scripts: None, barcodes: None, undo: Vec::new(), redo: Vec::new(), full_save: false, scrub: false, fonts: Default::default(), scans: Default::default(), edited: false, layers: Default::default() };
                    let info = info_of(doc, &entry);
                    docs.insert(doc, entry);
                    Ok(info)
                })();
                out.reply(id, r);
            }
            Request::Open { doc: doc_id, path, shown_as, password, identity, generation } => {
                let result = (|| -> Result<(OpenResult, Vec<u8>), eng::OpenError> {
                    let (doc, password, seal) = load(pdfium, &path, password.as_deref(), identity.as_ref(), None)?;
                    // Pas de miniature lisible dans les récents pour un document qu'il faut déverrouiller.
                    let thumbnail = if password.is_some() { Vec::new() } else { eng::thumbnail_png(&doc, 160).unwrap_or_default() };
                    let edited = shown_as.is_some();
                    let shown = shown_as.unwrap_or_else(|| path.clone());
                    // Copie de récupération : empreinte du fichier d'origine s'il existe encore.
                    let fingerprint = eng::fingerprint(&shown).or_else(|_| eng::fingerprint(&path)).map_err(|e| eng::OpenError::Other(e.to_string()))?;
                    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    let entry = Entry { doc, mtime: eng::file_mtime(&shown), path: shown, password, seal, generation: generation.max(1), fingerprint, outline: None, form_scripts: None, barcodes: None, undo: Vec::new(), redo: Vec::new(), full_save: false, scrub: false, fonts: Default::default(), scans: Default::default(), edited, layers: Default::default() };
                    let info = info_of(doc_id, &entry);
                    docs.insert(doc_id, entry);
                    Ok((OpenResult { info, size }, thumbnail))
                })();
                match result {
                    Ok((r, thumb)) => out.reply_with(id, Ok((r, thumb))),
                    // Erreur typée (mot de passe, fichier endommagé…) : l'interface y réagit.
                    Err(e) => out.send(Answer::Err { id, error: serde_json::to_value(&e).unwrap_or(Value::Null) }, &[]),
                }
            }
            Request::TextLayer { doc, page } => {
                let r = get(&docs, doc).and_then(|e| {
                    let p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
                    eng::text_layer(&p).map_err(|e| e.to_string())
                });
                out.reply(id, r);
            }
            Request::Reading { doc, page } => {
                let r = get(&docs, doc).and_then(|e| {
                    let p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
                    eng::structure::read(&e.doc, &p).map_err(|e| e.to_string())
                });
                out.reply(id, r);
            }
            Request::Annot { doc, page, op } => {
                let changes = !matches!(op, AnnotOp::List);
                let r = annot(&mut docs, doc, page, op, data);
                if changes && r.is_ok() {
                    forget_page_history(&mut docs, doc);
                }
                out.reply(id, r);
            }
            Request::TextEdit { doc, page, op } => {
                out.reply(id, text_edit(pdfium, &mut docs, doc, page, op));
            }
            Request::PageText { doc, page, op } => {
                let changes = !matches!(op, PageTextOp::List);
                let r = page_text(&mut docs, doc, page, op);
                if changes && r.is_ok() {
                    forget_page_history(&mut docs, doc);
                }
                out.reply(id, r);
            }
            Request::Pages { doc, op } => {
                out.reply(id, page_op(pdfium, &mut docs, doc, op));
            }
            Request::Stamps { doc, op } => {
                out.reply(id, stamps(pdfium, &mut docs, doc, op));
            }
            Request::Ocr { doc, op } => {
                out.reply(id, ocr(&mut docs, doc, op));
            }
            Request::Scan { doc, op } => {
                out.reply(id, scan(pdfium, &mut docs, doc, op));
            }
            Request::Redact { doc, areas, fill } => {
                out.reply(id, redact(pdfium, &mut docs, doc, areas, fill));
            }
            Request::EditLink { doc, op } => {
                out.reply(id, links_op(pdfium, &mut docs, doc, op));
            }
            Request::Articles { doc, list } => {
                out.reply(id, articles(pdfium, &mut docs, doc, list));
            }
            Request::EditDocument { doc, op } => {
                out.reply(id, document_op(pdfium, &mut docs, doc, op));
            }
            Request::PageImages { doc, page, op } => {
                out.reply(id, page_images(pdfium, &mut docs, doc, page, op));
            }
            Request::FormEdit { doc, page, op, select } => {
                out.reply(id, form_edit(pdfium, &mut docs, doc, page, op, select));
            }
            Request::FormDetect { doc, page, bases, choice } => {
                out.reply(id, form_detect(pdfium, &mut docs, doc, page, &bases, &choice));
            }
            Request::Certs { op } => {
                let r = match op {
                    CertOp::List => eng::certs::list().and_then(|l| Ok(serde_json::to_value(l)?)),
                    CertOp::Check { source } => eng::certs::open(&source).and_then(|s| Ok(serde_json::to_value(s.identity())?)),
                    CertOp::Create { new } => eng::certs::create(&new).and_then(|i| Ok(serde_json::to_value(i)?)),
                    CertOp::Describe { recipient } => eng::certs::describe(&recipient).and_then(|i| Ok(serde_json::to_value(i)?)),
                    CertOp::SavePublic { source, path } => eng::certs::save_public(&source, &path).map(|()| Value::Null),
                };
                out.reply(id, r.map_err(|e| e.to_string()));
            }
            Request::Sign { doc, req, picture, target } => {
                out.reply(id, sign_doc(pdfium, &mut docs, doc, &req, data.split_at_checked(picture).unwrap_or_default(), target));
            }
            Request::Signatures { doc } => out.reply(id, signatures(pdfium, &docs, doc)),
            Request::SignedVersion { doc, end } => {
                let r = saved_file(&docs, doc).and_then(|(_, mut bytes)| {
                    let end = usize::try_from(end).ok().filter(|e| *e <= bytes.len()).ok_or("version introuvable")?;
                    bytes.truncate(end);
                    Ok(((), bytes))
                });
                out.reply_with(id, r);
            }
            Request::Compare { doc, other } => {
                let r = get(&docs, doc).and_then(|a| get(&docs, other).and_then(|b| eng::compare::texts(&a.doc, &b.doc).map_err(|e| e.to_string())));
                out.reply(id, r);
            }
            Request::CompareLook { doc, other, old, new } => {
                let r = get(&docs, doc).and_then(|a| get(&docs, other).and_then(|b| eng::compare::look(&a.doc, &b.doc, old, new).map_err(|e| e.to_string())));
                out.reply(id, r);
            }
            Request::ExtractPages { doc, pages, target } => {
                let r = get(&docs, doc).and_then(|e| {
                    may_copy_out(&e.doc)?;
                    eng::pages::extract(pdfium, &e.doc, &pages, &target).map_err(|e| e.to_string())?;
                    Ok(std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0))
                });
                out.reply(id, r);
            }
            Request::SplitPages { doc, per_file, folder } => {
                out.reply(id, get(&docs, doc).and_then(|e| split(pdfium, e, per_file, &folder)));
            }
            Request::Combine { sources, target, image_page } => {
                out.reply(id, combine(pdfium, &sources, &target, &image_page));
            }
            Request::NumberFile { path, numbering } => {
                out.reply(id, number_file(pdfium, &path, numbering));
            }
            Request::FindInFile { path, from, count, query, match_case, whole_word } => {
                out.reply(id, find_in_file(pdfium, &mut finding, path, from, count, &query, (match_case, whole_word)));
            }
            Request::Create { content, target } => {
                out.reply(id, create(pdfium, content, data, &target));
            }
            Request::Audit { doc } => {
                out.reply(id, get(&docs, doc).and_then(audit_doc));
            }
            Request::Compress { doc, options, target } => {
                out.reply(id, compress_doc(pdfium, &mut docs, doc, options, target));
            }
            Request::Clean { doc, options, target } => {
                out.reply(id, clean_doc(pdfium, &mut docs, doc, options, target));
            }
            Request::ExportText { doc, pages, target } => {
                let r = get(&docs, doc).and_then(|e| {
                    // Le texte du document en est une copie : refusé si l'auteur interdit la copie.
                    if !eng::permissions(&e.doc).copy {
                        return Err("copy_forbidden".to_string());
                    }
                    let text = eng::export::text(&e.doc, &pages).map_err(|e| e.to_string())?;
                    eng::atomic_write(&target, |f| {
                        use std::io::Write;
                        f.write_all(text.as_bytes())?;
                        Ok(())
                    })
                    .map_err(|err| if err.to_string().contains("os error 32") || err.to_string().contains("os error 5") { "file_locked".to_string() } else { err.to_string() })?;
                    Ok(serde_json::json!({ "path": target.display().to_string(), "chars": text.chars().count() }))
                });
                out.reply(id, r);
            }
            Request::ExportOffice { doc, step } => {
                out.reply(id, office_step(pdfium, &mut docs, &mut export, doc, step));
            }
            Request::Protect { doc, protection, target } => {
                out.reply(id, protect_doc(pdfium, &mut docs, doc, protection, target));
            }
            Request::Seal { doc, sealing, target } => {
                out.reply(id, seal_doc(pdfium, &mut docs, doc, &sealing, target));
            }
            Request::ExportImage { doc, page, options, target, unique } => {
                let r = docs.get_mut(&doc).ok_or("document fermé".to_string()).and_then(|e| {
                    // Une image du contenu en est une copie : refusée si l'auteur interdit la copie.
                    if !eng::permissions(&e.doc).copy {
                        return Err("copy_forbidden".to_string());
                    }
                    let target = if unique { free_file(&target) } else { target };
                    let p = shown(pdfium, e).pages().get(page).map_err(|e| format!("{e:?}"))?;
                    let result = eng::export::export_page(&p, &options, &target).map_err(|e| e.to_string())?;
                    Ok(ExportedImage { path: target.display().to_string(), result })
                });
                out.reply(id, r);
            }
            Request::CountHighlights { doc, page } => {
                let r = get(&docs, doc).and_then(|e| {
                    let p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
                    Ok(eng::count_annotations(&p, PdfPageAnnotationType::Highlight))
                });
                out.reply(id, r);
            }
            Request::Links { doc, page } => {
                let r = get(&docs, doc).and_then(|e| {
                    let p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
                    Ok(eng::page_links(&e.doc, &p))
                });
                out.reply(id, r);
            }
            Request::Fields { doc, page } => {
                let r = get(&docs, doc).and_then(|e| {
                    let p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
                    Ok(eng::fill::fields(&e.doc, &p, page))
                });
                out.reply(id, r);
            }
            Request::SetField { doc, page, index, input, scripts } => {
                let r = docs.get_mut(&doc).ok_or("document fermé".to_string()).and_then(|e| {
                    let p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
                    let old = eng::fill::fields(&e.doc, &p, page).into_iter().find(|f| f.index == index).map(|f| f.value).unwrap_or_default();
                    eng::fill::set_field(&e.doc, &p, index, &input).map_err(|e| e.to_string())?;
                    // Calculs et validations : seulement si le formulaire en a (vérifié une fois).
                    // Préférence coupée : aucun calcul ni aucune vérification (même standard).
                    let has = scripts && *e.form_scripts.get_or_insert_with(|| eng::formcalc::has_scripts(&eng::formcalc::collect(&e.doc)));
                    let mut outcome = if has { eng::formcalc::after_change(&e.doc, page, index, &old, scripts).map_err(|e| e.to_string())? } else { Default::default() };
                    draw_barcodes(e, &mut outcome)?;
                    Ok(SetFieldResult { fields: eng::fill::fields(&e.doc, &p, page), outcome })
                });
                forget_page_history(&mut docs, doc);
                out.reply(id, r);
            }
            Request::Bookmarks { doc } => {
                let r = get(&docs, doc).map(|e| match &e.outline {
                    Some(items) => outline_as_bookmarks(items),
                    None => eng::bookmarks(&e.doc),
                });
                out.reply(id, r);
            }
            Request::SetBookmarks { doc, items } => {
                let r = docs.get_mut(&doc).ok_or("document fermé".to_string()).and_then(|e| {
                    if eng::is_encrypted(&e.doc) {
                        return Err("encrypted".to_string());
                    }
                    if eng::outline::count(&items) > eng::outline::MAX_ITEMS {
                        return Err("trop de signets".to_string());
                    }
                    e.outline = Some(items);
                    e.undo.clear();
                    e.redo.clear();
                    Ok(())
                });
                out.reply(id, r);
            }
            Request::Layers { doc, op } => {
                out.reply(id, docs.get_mut(&doc).ok_or("document fermé".to_string()).and_then(|e| layers(pdfium, e, op)));
            }
            Request::Attachments { doc } => {
                out.reply(id, get(&docs, doc).map(|e| eng::navigation::attachments(&e.doc)));
            }
            Request::AttachmentBytes { doc, source } => {
                out.reply_with(id, get(&docs, doc).and_then(|e| attachment(e, &source).map_err(|e| e.to_string())));
            }
            Request::SearchSnippets { doc, from, count, query, match_case, whole_word, already } => {
                let r = get(&docs, doc).and_then(|e| eng::navigation::search_snippets(&e.doc, from, count, &query, match_case, whole_word, already).map_err(|e| e.to_string()));
                out.reply(id, r);
            }
            Request::Properties { doc } => {
                out.reply(id, get(&docs, doc).map(|e| eng::properties::properties(&e.doc, &e.path)));
            }
            Request::PageEdges { doc, page } => {
                out.reply(id, get(&docs, doc).and_then(|e| eng::crop::edges(&e.doc, page).map_err(|e| e.to_string())));
            }
            Request::Search { doc, from, count, query, match_case, whole_word } => {
                let r = get(&docs, doc).and_then(|e| eng::search(&e.doc, from, count, &query, match_case, whole_word).map_err(|e| e.to_string()));
                out.reply(id, r);
            }
            Request::Save { doc, path, force } => {
                let r = save(pdfium, &mut docs, doc, path, force);
                out.reply(id, r);
            }
            Request::Close { doc } => {
                docs.remove(&doc);
                export = export.filter(|j| j.doc != doc);
                if printing.as_ref().is_some_and(|p| p.doc == doc) {
                    printing.as_mut().unwrap().cancelled = true;
                }
                out.reply(id, Ok(()));
            }
            Request::Tile { doc, page, scale, x, y, size } => {
                let r = docs.get_mut(&doc).ok_or("document fermé".to_string()).and_then(|e| {
                    let p = shown(pdfium, e).pages().get(page).map_err(|e| format!("{e:?}"))?;
                    let tile = eng::render_tile(&p, scale, x, y, size).map_err(|e| e.to_string())?;
                    eng::tile_webp(&tile).map_err(|e| e.to_string())
                });
                out.reply_with(id, r.map(|webp| ((), webp)));
            }
            // Double garde : l'application ne transmet ces demandes qu'en test, et le moteur vérifie
            // aussi la variable (héritée de l'application).
            Request::TestCrash { .. } if std::env::var("PDFREADER_E2E").is_ok() => std::process::abort(),
            Request::TestHang { .. } if std::env::var("PDFREADER_E2E").is_ok() => loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            },
            Request::TestCrash { .. } | Request::TestHang { .. } => out.reply::<()>(id, Err("refusé".into())),
        }
    }
}

/// Plantage : pas de fenêtre « PDFReader a cessé de fonctionner » pour le processus moteur,
/// l'application s'en charge (elle relance le moteur et prévient l'utilisateur).
fn quiet_crashes() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode};
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
}

fn get(docs: &HashMap<u32, Entry>, doc: u32) -> Result<&Entry, String> {
    docs.get(&doc).ok_or_else(|| "document fermé".to_string())
}

/// Signatures numériques posées (un champ de signature vide ne compte pas).
fn signature_count(doc: &PdfDocument) -> usize {
    doc.signatures().iter().filter(|s| !s.bytes().is_empty()).count()
}

fn info_of(id: u32, e: &Entry) -> DocInfo {
    let doc = &e.doc;
    let pages = doc.pages().iter().map(|p| [p.width().value, p.height().value]).collect();
    DocInfo {
        id,
        path: e.path.display().to_string(),
        name: e.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        title: doc.metadata().get(PdfDocumentMetadataTagType::Title).map(|t| t.value().to_string()).filter(|t| !t.is_empty()),
        page_count: doc.pages().len(),
        pages,
        labels: eng::labels::shown(doc),
        encrypted: e.password.is_some(),
        sealed: e.seal.is_some(),
        has_form: doc.form().is_some(),
        is_xfa: doc.form().map(|f| matches!(f.form_type(), PdfFormType::XfaFull | PdfFormType::XfaForeground)).unwrap_or(false),
        signature_count: signature_count(doc),
        permissions: serde_json::to_value(eng::permissions(doc)).unwrap_or(Value::Null),
        attachment_count: doc.attachments().len(),
        from_internet: eng::navigation::from_internet(&e.path),
        bookmarks_editable: !eng::is_encrypted(doc),
        fingerprint: e.fingerprint.clone(),
        view_state: None,
        generation: e.generation,
    }
}

fn annot(docs: &mut HashMap<u32, Entry>, doc: u32, page: i32, op: AnnotOp, data: Vec<u8>) -> Result<AnnotResult, String> {
    use eng::annotations as an;
    let e = docs.get_mut(&doc).ok_or("document fermé")?;
    let mut p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
    let id = match op {
        AnnotOp::List => None,
        AnnotOp::Markup { kind, rects, color, opacity, author } => Some(an::add_markup(&mut p, &kind, &rects, color, opacity, &author)),
        AnnotOp::Note { x, y, contents, color, author } => Some(an::add_note(&mut p, x, y, &contents, color, &author)),
        AnnotOp::Ink { strokes, color, opacity, width, author } => Some(an::add_ink(&mut p, &strokes, color, opacity, width, &author)),
        AnnotOp::Text { x, y, text, size, color, author } => Some(eng::fill::add_text(&e.doc, &mut p, x, y, &text, size, color, &author)),
        AnnotOp::Mark { x, y, size, cross, color, author } => Some(eng::fill::add_mark(&mut p, x, y, size, cross, color, &author)),
        AnnotOp::TextBox { rect, text, size, color, filled, anchor, author } => {
            Some(eng::fill::add_textbox(&e.doc, &mut p, rect, &text, size, color, filled.then_some([255, 255, 255]), anchor, &author))
        }
        AnnotOp::Image { rect, kind, author } => Some(eng::fill::add_image(&e.doc, &mut p, rect, &data, &kind, &author)),
        AnnotOp::Update { id, patch } => {
            // Le texte d'une zone de texte est aussi dessiné : il est réécrit sur place.
            let drawn = match &patch.contents {
                Some(text) => eng::fill::rewrite(&e.doc, &mut p, &id, text).map_err(|e| e.to_string())?,
                None => false,
            };
            if !drawn {
                an::update(&mut p, &id, &patch).map_err(|e| e.to_string())?;
            }
            None
        }
        AnnotOp::Delete { id } => {
            let joined = an::list(&p, page).iter().any(|a| a.id == id && a.kind == "file");
            an::delete(&mut p, &id).map_err(|e| e.to_string())?;
            // Un document signé garde forcément ses versions précédentes : le réécrire casserait la signature.
            if joined && signature_count(&e.doc) == 0 {
                (e.full_save, e.scrub) = (true, true);
            }
            None
        }
        AnnotOp::Shape { kind, points, color, opacity, width, fill, author } => Some(an::add_shape(&mut p, &kind, &points, color, opacity, width, fill, &author)),
        AnnotOp::Stamp { x, y, preset, label, subtitle, author } => Some(eng::fill::add_preset_stamp(&e.doc, &mut p, &mut e.fonts, x, y, &preset, &label, subtitle.as_deref(), &author)),
        AnnotOp::CustomStamp { x, y, look, author } => Some(eng::fill::add_custom_stamp(&e.doc, &mut p, &mut e.fonts, x, y, &look, &data, &author)),
        AnnotOp::File { x, y, name, color, author } => Some(an::add_file(&e.doc, &mut p, x, y, &name, &data, color, &author)),
        AnnotOp::Reply { parent, contents, author } => Some(an::add_reply(&mut p, &parent, &contents, &author)),
        AnnotOp::React { parent, reaction, author } => an::react(&mut p, &parent, &reaction, &author).transpose(),
        AnnotOp::Status { id, status, marked, author } => {
            an::set_status(&mut p, &id, status.as_deref(), marked, &author).map_err(|e| e.to_string())?;
            None
        }
    };
    let id = id.transpose().map_err(|e| e.to_string())?;
    Ok(AnnotResult { id, annots: an::list(&p, page) })
}

fn start_print(docs: &HashMap<u32, Entry>, doc: u32, opts: eng::print_win::PrintOptions) -> Result<(eng::print_win::PrintJob, bool), String> {
    let e = get(docs, doc)?;
    let perms = eng::permissions(&e.doc);
    if !perms.print {
        return Err("print_forbidden".to_string());
    }
    let count = e.doc.pages().len();
    let pages: Vec<i32> = opts.pages.iter().copied().filter(|p| (0..count).contains(p) || (*p == -1 && opts.grid.is_some())).collect();
    if pages.iter().all(|p| *p < 0) {
        return Err("aucune page à imprimer".to_string());
    }
    let mut opts = opts;
    opts.pages = pages;
    if opts.title.is_empty() {
        opts.title = e.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    }
    let job = eng::print_win::PrintJob::start(&opts).map_err(|e| e.to_string())?;
    Ok((job, perms.print_high_quality))
}

/// Une étape de l'export vers Word, Excel ou PowerPoint ; le bilan à la fin, rien avant.
fn office_step(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, current: &mut Option<OfficeJob>, doc: u32, step: OfficeStep) -> Result<Option<eng::word::Report>, String> {
    let locked = |m: String| if m.contains("os error 32") || m.contains("os error 5") { "file_locked".to_string() } else { m };
    match step {
        OfficeStep::Start { target, sheets, slides } => {
            *current = None;
            let e = docs.get_mut(&doc).ok_or("document fermé")?;
            // Le contenu exporté est une copie : refusé si l'auteur interdit la copie.
            if !eng::permissions(&e.doc).copy {
                return Err("copy_forbidden".into());
            }
            // Une copie entière du document reste en mémoire pendant l'export.
            if std::fs::metadata(&e.path).is_ok_and(|m| m.len() > eng::outline::MAX_FILE_BYTES) {
                return Err("file_too_big".into());
            }
            if target.exists() {
                std::fs::OpenOptions::new().write(true).open(&target).map_err(|e| locked(e.to_string()))?;
            }
            let plain = eng::security::plain_bytes(shown(pdfium, e)).map_err(|e| e.to_string())?;
            let plain = eng::word::visible(pdfium, plain).map_err(|e| e.to_string())?;
            let copy = pdfium.load_pdf_from_byte_vec(plain, None).map_err(|e| format!("{e:?}"))?;
            let title = e.path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let export = if slides.is_some() { eng::word::Export::slides() } else { eng::word::Export::new() };
            *current = Some(OfficeJob { doc, copy, export, title, target, sheets, slides });
            Ok(None)
        }
        OfficeStep::Page { page } => {
            // Absent si le moteur a redémarré entre-temps.
            let job = current.as_mut().filter(|j| j.doc == doc).ok_or("export_lost")?;
            eng::word::flatten(&job.copy, page).and_then(|_| job.export.page(&job.copy, page)).map_err(|e| e.to_string())?;
            Ok(None)
        }
        OfficeStep::Finish => {
            let job = current.take().filter(|j| j.doc == doc).ok_or("export_lost")?;
            let made = match (&job.sheets, &job.slides) {
                (_, Some(o)) => job.export.finish_slides(&job.title, &job.target, o),
                (Some(o), _) => job.export.finish_sheets(&job.title, &job.target, o),
                _ => job.export.finish(&job.title, &job.target),
            };
            made.map(Some).map_err(|e| locked(format!("{e:#}")))
        }
        OfficeStep::Cancel => {
            *current = None;
            Ok(None)
        }
    }
}

/// Rien en attente : une face de plus pour l'impression en cours.
fn print_next_page(pdfium: &'static Pdfium, printing: &mut Option<ActivePrint>, docs: &mut HashMap<u32, Entry>, out: &mut Out) {
    let Some(mut p) = printing.take() else { return };
    if p.cancelled {
        out.reply::<()>(p.id, Err("print_cancelled".into()));
        return; // la tâche abandonnée annule le document côté spouleur
    }
    let Some(e) = docs.get_mut(&p.doc) else {
        out.reply::<()>(p.id, Err("document fermé".into()));
        return;
    };
    let n = p.job.sides();
    if p.next >= n {
        out.reply(p.id, p.job.finish().map(|_| n).map_err(|e| e.to_string()));
        return;
    }
    match p.job.side(shown(pdfium, e), p.next, p.vector) {
        Ok(()) => {
            p.next += 1;
            out.send(Answer::Progress { id: p.id, done: p.next, total: n }, &[]);
            *printing = Some(p);
        }
        Err(err) => out.reply::<()>(p.id, Err(err.to_string())),
    }
}

/// Le document porte-t-il la certification de son auteur (/DocMDP) ?
fn certified(doc: &PdfDocument) -> bool {
    doc.signatures().iter().any(|s| s.modification_detection_permission().is_ok())
}

/// Les modifications en attente dépassent-elles ce que l'auteur permet ? Le fichier à écrire est
/// préparé en mémoire et comparé à la version enregistrée, comme le fera la vérification.
fn breaks_certification(e: &Entry) -> bool {
    if !certified(&e.doc) || std::fs::metadata(&e.path).is_ok_and(|m| m.len() > eng::outline::MAX_FILE_BYTES) {
        return false;
    }
    let mut after = Vec::new();
    let Ok(before) = std::fs::read(&e.path) else { return false };
    if e.doc.save_to_writer_with_flags(&mut after, 1).is_err() {
        return false;
    }
    with_pending(e, after, true).is_ok_and(|after| eng::signatures::breaks_certification(&before, &after, e.password.as_deref()))
}

/// Enregistre (sur place ou ailleurs), puis recharge le document depuis le fichier écrit pour que
/// les enregistrements suivants s'appuient sur la nouvelle version.
fn save(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, target: Option<PathBuf>, force: bool) -> Result<SaveResult, String> {
    let e = get(docs, id)?;
    let same_file = target.as_ref().map(|t| same_path(t, &e.path)).unwrap_or(true);
    let target = target.unwrap_or_else(|| e.path.clone());
    if same_file && eng::file_mtime(&e.path) != e.mtime {
        return Err("file_changed".into());
    }
    // Fichier réécrit : ses signatures numériques ne seraient plus valides.
    if (e.full_save || e.seal.is_some()) && !force && signature_count(&e.doc) > 0 {
        return Err("breaks_signature".into());
    }
    if !e.full_save && e.seal.is_none() && !force && breaks_certification(e) {
        return Err("breaks_certification".into());
    }
    // Sur place : incrémental (préserve les signatures). Ailleurs : incrémental aussi, le fichier
    // d'origine est recopié en tête puis la mise à jour ajoutée.
    let how = eng::Saving { incremental: !e.full_save, scrub: e.scrub, password: e.password.as_deref(), replies_from: replies_from(e, !e.full_save), seal: e.seal.as_ref() };
    let written = eng::save_as(pdfium, &e.doc, &target, &how);
    written.map_err(|err| {
        if err.to_string().contains("os error 32") || err.to_string().contains("os error 5") {
            "file_locked".to_string()
        } else {
            err.to_string()
        }
    })?;
    if let Some(items) = &e.outline {
        eng::outline::write(&target, items, &frames(&e.doc)).map_err(|err| {
            let m = err.to_string();
            if m.contains("encrypted") || m.contains("file_too_big") { m } else { format!("bookmarks_failed: {m}") }
        })?;
    }
    let generation = e.generation + 1;
    let old_fingerprint = e.fingerprint.clone();
    let layers = e.layers.carried();
    let (doc, password, seal) = load(pdfium, &target, e.password.as_deref(), None, e.seal.as_ref()).map_err(|e| e.to_string())?;
    let bytes = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
    let fingerprint = eng::fingerprint(&target).map_err(|e| e.to_string())?;
    let entry = Entry { doc, path: target.clone(), password, seal, mtime: eng::file_mtime(&target), generation, fingerprint: fingerprint.clone(), outline: None, form_scripts: None, barcodes: None, undo: Vec::new(), redo: Vec::new(), full_save: false, scrub: false, fonts: Default::default(), scans: Default::default(), edited: false, layers };
    docs.insert(id, entry);
    Ok(SaveResult { path: target.display().to_string(), bytes, generation, fingerprint, old_fingerprint })
}

/// Lignes et paragraphes du texte existant de la page, et effet de la dernière modification.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TextEditResult {
    lines: Vec<eng::textedit::TextLine>,
    /// Absents si le document est trop gros pour être remis en page.
    paragraphs: Option<Vec<eng::textedit::TextLine>>,
    kept_font: bool,
    /// Le paragraphe, plus long, recouvre ce qui le suit.
    covers: bool,
    /// Ce qui le suit est descendu pour lui faire de la place.
    pushed: bool,
    can_undo: bool,
}

fn text_edit(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, doc: u32, page: i32, op: TextEditOp) -> Result<TextEditResult, String> {
    let e = docs.get_mut(&doc).ok_or("document fermé")?;
    let (mut kept_font, mut covers, mut pushed) = (true, false, false);
    let light = std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0) <= REFLOW_FILE_MAX;
    if let TextEditOp::Edit { objects, expected, text, whole } = op {
        if !eng::permissions(&e.doc).modify {
            return Err("modify_forbidden".into());
        }
        // Annulable : état complet mémorisé avant la modification (même pile que les pages).
        let before = page_state(e);
        let bytes = match &before {
            Some(s) => Some(std::borrow::Cow::Borrowed(&s.bytes)),
            None if light => e.doc.save_to_bytes().ok().map(std::borrow::Cow::Owned),
            None => None,
        };
        let password = eng::is_encrypted(&e.doc).then(|| e.password.clone().unwrap_or_default());
        let source = bytes.as_ref().map(|b| match &password {
            Some(p) => eng::paragraph::Source::Sealed(b, p),
            None => eng::paragraph::Source::Plain(b),
        });
        if let (Some(source), true) = (source, whole) {
            let r = eng::paragraph::reflow_in(pdfium, source, page, &objects, &expected, &text).map_err(|e| e.to_string())?;
            e.doc = pdfium.load_pdf_from_byte_vec(r.bytes, password.as_deref()).map_err(|e| format!("{e:?}"))?;
            e.fonts = eng::pagetext::FontCache::new();
            e.full_save = true;
            (kept_font, covers, pushed) = (r.kept_font, r.covers, r.pushed);
        } else if let Some(source) = source {
            let mut r = eng::textedit::rewrite_in(pdfium, source, page, &objects, &expected, &text).map_err(|e| e.to_string())?;
            let new = pdfium.load_pdf_from_byte_vec(std::mem::take(&mut r.bytes), password.as_deref()).map_err(|e| format!("{e:?}"))?;
            let mut fonts = eng::pagetext::FontCache::new();
            let p = new.pages().get(page).map_err(|e| format!("{e:?}"))?;
            eng::textedit::finish(&new, &p, &mut fonts, &r).map_err(|e| e.to_string())?;
            drop(p);
            e.doc = new;
            e.fonts = fonts;
            e.full_save = true;
            kept_font = r.kept_font;
        } else {
            // Document trop gros pour être copié : PDFium réécrit la page, sauf s'il en abîmerait le reste.
            if !eng::textedit::harmless(pdfium, &e.doc, page, &objects, &expected, &text).map_err(|e| e.to_string())? {
                return Err("page_fragile".into());
            }
            let mut p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
            kept_font = eng::textedit::edit(&e.doc, &mut p, &mut e.fonts, &objects, &expected, &text).map_err(|e| e.to_string())?.kept_font;
        }
        push_undo(e, before);
    }
    let p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
    Ok(TextEditResult { lines: eng::textedit::lines(&p, page), paragraphs: light.then(|| eng::paragraph::paragraphs(&p, page)), kept_font, covers, pushed, can_undo: !e.undo.is_empty() })
}

/// Filigrane, en-têtes et pieds de page : réglage en place ; après application ou retrait, document
/// à jour (nouvelle génération : toutes les pages changent) et nombre de pages ou d'objets touchés.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StampsResult {
    current: Option<eng::stamps::StampConfig>,
    /// Numérotation Bates en place.
    bates: Option<eng::bates::Bates>,
    count: usize,
    info: Option<DocInfo>,
    can_undo: bool,
    can_redo: bool,
}

fn stamps(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, op: StampOp) -> Result<StampsResult, String> {
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    if matches!(op, StampOp::Current) {
        return Ok(StampsResult { current: eng::stamps::current(&e.doc), bates: eng::bates::current(&e.doc), count: 0, info: None, can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() });
    }
    if !eng::permissions(&e.doc).modify {
        return Err("modify_forbidden".into());
    }
    let before = page_state(e);
    let file = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let r = match &op {
        StampOp::Apply { config, date } => eng::stamps::apply(pdfium, &e.doc, &mut e.fonts, config, &file, date).map(|r| {
            if let Some(doc) = r.doc {
                e.doc = doc;
                e.fonts.clear();
                e.full_save = true;
            }
            r.count
        }),
        StampOp::Remove => eng::stamps::remove(&e.doc),
        StampOp::Number { config } => eng::bates::apply(&e.doc, &mut e.fonts, config),
        StampOp::RemoveNumbers => eng::bates::remove(&e.doc),
        StampOp::Current => unreachable!(),
    };
    let count = match r {
        Ok(n) => n,
        Err(err) => {
            // Une page refusée en route peut laisser les autres déjà modifiées.
            if let Some(s) = before {
                restore(pdfium, e, s)?;
            }
            return Err(err.to_string());
        }
    };
    if count > 0 || matches!(op, StampOp::Apply { .. }) {
        match before {
            Some(s) => {
                e.undo.push(s);
                while e.undo.len() > UNDO_STATES || e.undo.iter().map(|s| s.bytes.len()).sum::<usize>() > UNDO_TOTAL {
                    e.undo.remove(0);
                }
            }
            None => e.undo.clear(),
        }
        e.redo.clear();
        e.generation += 1;
    }
    Ok(StampsResult { current: eng::stamps::current(&e.doc), bates: eng::bates::current(&e.doc), count, info: Some(info_of(id, e)), can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() })
}

/// Reconnaître le texte : langues, mots écrits sur une page (ou page laissée car elle a déjà du
/// texte), document à jour en fin de série ou après un retrait.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct OcrResult {
    languages: Vec<eng::ocr::OcrLanguage>,
    words: usize,
    skipped: bool,
    info: Option<DocInfo>,
    can_undo: bool,
    can_redo: bool,
}

/// Caviardage appliqué : ce qui a été retiré, document à jour.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RedactResult {
    report: eng::redact::RedactReport,
    info: DocInfo,
    can_undo: bool,
    can_redo: bool,
}

/// Caviarde les zones, puis relit le document purgé de ce que plus rien n'emploie : l'ancien
/// contenu ne peut plus revenir dans le fichier (enregistrement complet, jamais incrémental).
fn redact(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, areas: Vec<crate::protocol::RedactArea>, fill: [u8; 3]) -> Result<RedactResult, String> {
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    if !eng::permissions(&e.doc).modify {
        return Err("modify_forbidden".into());
    }
    // La purge passe par une copie en clair : un document protégé perdrait sa protection.
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    let before = page_state(e);
    let bytes = match &before {
        Some(s) => std::borrow::Cow::Borrowed(&s.bytes),
        None => std::borrow::Cow::Owned(e.doc.save_to_bytes().map_err(|err| format!("{err:?}"))?),
    };
    let areas: Vec<(i32, Vec<[f32; 4]>)> = areas.into_iter().map(|a| (a.page, a.rects)).collect();
    // Le document ouvert ne change qu'une fois tout réussi.
    let (out, report) = eng::redact::apply(pdfium, &bytes, &areas, fill).map_err(|err| err.to_string())?;
    drop(bytes);
    let purged = eng::redact::purge(&out).map_err(|err| err.to_string())?;
    e.doc = pdfium.load_pdf_from_byte_vec(purged, None).map_err(|err| format!("{err:?}"))?;
    e.fonts.clear();
    e.full_save = true;
    push_undo(e, before);
    e.generation += 1;
    Ok(RedactResult { report, info: info_of(id, e), can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() })
}

/// Page étudiée (`report`) ; à la fin, document à jour s'il a changé.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanResult {
    report: Option<eng::scans::ScanReport>,
    info: Option<DocInfo>,
    can_undo: bool,
    can_redo: bool,
}

/// Redresser et nettoyer un scan : les pages sont étudiées une à une, puis écrites ensemble dans une
/// copie en clair, relue ensuite. Le document ouvert ne change qu'une fois tout réussi.
fn scan(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, op: ScanOp) -> Result<ScanResult, String> {
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    if !eng::permissions(&e.doc).modify {
        return Err("modify_forbidden".into());
    }
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    let mut r = ScanResult::default();
    match op {
        ScanOp::Page { page, first, options } => {
            if first {
                e.scans = (e.generation, Vec::new());
            }
            let p = e.doc.pages().get(page).map_err(|err| format!("{err:?}"))?;
            let fix = eng::scans::study(&p, page, &options).map_err(|err| err.to_string())?;
            r.report = Some(fix.report);
            if fix.report.changed() {
                e.scans.1.push(fix);
            }
        }
        ScanOp::Finish => {
            let (generation, fixes) = std::mem::take(&mut e.scans);
            if generation != e.generation {
                return Err("document_changed".into());
            }
            if !fixes.is_empty() {
                let before = page_state(e);
                let bytes = match &before {
                    Some(s) => std::borrow::Cow::Borrowed(&s.bytes),
                    None => std::borrow::Cow::Owned(e.doc.save_to_bytes().map_err(|err| format!("{err:?}"))?),
                };
                let out = eng::scans::apply(pdfium, &bytes, fixes).map_err(|err| err.to_string())?;
                drop(bytes);
                e.doc = pdfium.load_pdf_from_byte_vec(out, None).map_err(|err| format!("{err:?}"))?;
                e.fonts.clear();
                e.full_save = true;
                push_undo(e, before);
                e.generation += 1;
                r.info = Some(info_of(id, e));
            }
        }
        ScanOp::Cancel => e.scans.1.clear(),
    }
    (r.can_undo, r.can_redo) = (!e.undo.is_empty(), !e.redo.is_empty());
    Ok(r)
}

/// Calques du document (aucun : liste vide) et leur état à l'écran.
#[derive(Debug, Default, Serialize)]
struct LayersResult {
    rows: Vec<eng::layerview::Row>,
    /// Calques affichés, par rang.
    on: Vec<usize>,
    /// L'affichage diffère de celui que demande le document.
    changed: bool,
    /// Les pages sont à redessiner.
    redraw: bool,
    /// Nombre d'articles, comptés à la même lecture du document.
    articles: usize,
}

/// Articles du document ; après une modification, document à jour.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArticlesResult {
    articles: Vec<eng::articles::Article>,
    info: Option<DocInfo>,
    can_undo: bool,
    can_redo: bool,
}

fn articles(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, list: Option<Vec<eng::articles::Article>>) -> Result<ArticlesResult, String> {
    let mut info = None;
    if let Some(list) = list {
        info = Some(rewrite(pdfium, docs, id, |bytes, doc| eng::articles::write(bytes, &list, &frames(doc)))?.info);
    }
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    survey(pdfium, e)?;
    Ok(ArticlesResult { articles: e.layers.articles.clone(), info, can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() })
}

/// Lit les calques et les articles, si le document a changé depuis.
fn survey(pdfium: &'static Pdfium, e: &mut Entry) -> Result<(), String> {
    if e.layers.list.as_ref().is_some_and(|(g, _)| *g == e.generation) {
        return Ok(());
    }
    let (list, articles) = read_plain(e, eng::articles::survey)?;
    let list = list.unwrap_or_default();
    let count = e.doc.pages().len();
    e.layers.articles = eng::articles::shown(articles, |p| (0..count).contains(&p).then(|| e.doc.pages().get(p).ok().map(|p| eng::Frame::of(&p))).flatten());
    // Annotations d'un calque masqué : la copie les cache, que l'utilisateur ait choisi ou non.
    let redraw = list.hidden_notes && !e.layers.used;
    e.layers.used |= list.hidden_notes;
    e.layers.stale |= redraw;
    e.layers.redraw |= redraw;
    e.layers.list = Some((e.generation, list));
    // Choix faits sur d'autres calques (pages remplacées, nettoyage…) : vérifiés aussitôt.
    shown(pdfium, e);
    Ok(())
}

/// Contenu en clair du document : le fichier lui-même tant que rien n'a changé (bien plus rapide
/// qu'une copie faite par PDFium), sinon une copie.
fn read_plain<T>(e: &Entry, read: impl Fn(&[u8]) -> anyhow::Result<T>) -> Result<T, String> {
    if std::fs::metadata(&e.path).is_ok_and(|m| m.len() > eng::outline::MAX_FILE_BYTES) {
        return Err("file_too_big".into());
    }
    if !e.edited
        && !eng::is_encrypted(&e.doc)
        && eng::file_mtime(&e.path) == e.mtime
        && let Ok(bytes) = std::fs::read(&e.path)
        && let Ok(r) = read(&bytes)
    {
        return Ok(r);
    }
    read(&eng::security::plain_bytes(&e.doc).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Copie du document qui montre les calques choisis (None : le document convient).
fn arrange(pdfium: &'static Pdfium, e: &Entry) -> Result<Option<PdfDocument<'static>>, String> {
    let Some((_, list)) = &e.layers.list else { return Ok(None) };
    match read_plain(e, |b| eng::layerview::arranged(b, list, &e.layers.choices))? {
        Some(bytes) => pdfium.load_pdf_from_byte_vec(bytes, None).map(Some).map_err(|err| format!("{err:?}")),
        None => Ok(None),
    }
}

/// Document à dessiner : celui qui est ouvert, ou sa copie aux calques choisis, refaite si le document
/// a changé. Si elle ne peut plus l'être (les calques ne sont plus les mêmes), les choix sont oubliés.
fn shown<'a>(pdfium: &'static Pdfium, e: &'a mut Entry) -> &'a PdfDocument<'static> {
    if e.layers.used && e.layers.stale {
        e.layers.view = arrange(pdfium, e).unwrap_or_else(|_| {
            e.layers.choices.clear();
            None
        });
        e.layers.stale = false;
    }
    e.layers.view.as_ref().unwrap_or(&e.doc)
}

fn layers(pdfium: &'static Pdfium, e: &mut Entry, op: LayerOp) -> Result<LayersResult, String> {
    survey(pdfium, e)?;
    let Some((_, list)) = &e.layers.list else { return Ok(LayersResult::default()) };
    let mut choices = e.layers.choices.clone();
    match op {
        LayerOp::List => {}
        LayerOp::Show { index, on } => list.show(&mut choices, index, on),
        LayerOp::All { on } => list.show_all(&mut choices, on),
        LayerOp::Reset => choices.clear(),
    }
    if choices != e.layers.choices {
        let before = std::mem::replace(&mut e.layers.choices, choices);
        match arrange(pdfium, e) {
            Ok(view) => {
                (e.layers.view, e.layers.used, e.layers.stale) = (view, true, false);
                e.layers.redraw = true;
            }
            Err(err) => {
                e.layers.choices = before;
                return Err(err);
            }
        }
    }
    let redraw = std::mem::take(&mut e.layers.redraw);
    let Some((_, list)) = &e.layers.list else { return Ok(LayersResult::default()) };
    Ok(LayersResult {
        on: (0..list.len()).filter(|i| list.is_on(&e.layers.choices, *i)).collect(),
        rows: list.rows.clone(),
        changed: !e.layers.choices.is_empty(),
        redraw,
        articles: e.layers.articles.len(),
    })
}

/// Lien ajouté, modifié ou supprimé : document à jour.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinksResult {
    info: DocInfo,
    can_undo: bool,
    can_redo: bool,
}

/// Les liens sont écrits par lopdf dans une copie en clair, relue ensuite (annulable).
fn links_op(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, op: eng::links::LinkOp) -> Result<LinksResult, String> {
    rewrite(pdfium, docs, id, |bytes, doc| eng::links::apply(bytes, &op, &frames(doc)))
}

/// Propriétés et numéros de pages, écrits de la même façon.
fn document_op(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, op: DocOp) -> Result<LinksResult, String> {
    rewrite(pdfium, docs, id, |bytes, _| match &op {
        DocOp::Describe { description } => eng::metadata::describe(bytes, description, &eng::annotations::pdf_date_now()),
        DocOp::Number { numbering } => eng::labels::number(bytes, numbering.as_ref()),
    })
}

fn rewrite(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, change: impl Fn(&[u8], &PdfDocument) -> anyhow::Result<Vec<u8>>) -> Result<LinksResult, String> {
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    if !eng::permissions(&e.doc).modify {
        return Err("modify_forbidden".into());
    }
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    let before = page_state(e);
    let bytes = e.doc.save_to_bytes().map_err(|err| format!("{err:?}"))?;
    let out = change(&bytes, &e.doc).map_err(|err| err.to_string())?;
    e.doc = pdfium.load_pdf_from_byte_vec(out, None).map_err(|err| format!("{err:?}"))?;
    e.fonts.clear();
    e.full_save = true;
    push_undo(e, before);
    e.generation += 1;
    Ok(LinksResult { info: info_of(id, e), can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() })
}

/// Images de la page ; après une modification, image touchée (rang dans la liste) et document à jour.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PageImagesResult {
    images: Vec<eng::pageimages::PageImage>,
    selected: Option<usize>,
    info: Option<DocInfo>,
    can_undo: bool,
    can_redo: bool,
}

/// Les images sont retouchées dans le flux de la page, par lopdf, sur une copie en clair relue
/// ensuite (annulable) : le reste de la page n'est pas régénéré.
fn page_images(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, page: i32, op: Option<eng::pageimages::ImageOp>) -> Result<PageImagesResult, String> {
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    let read = |doc: &PdfDocument| -> Result<(Vec<eng::pageimages::PageImage>, eng::Frame), String> {
        let p = doc.pages().get(page).map_err(|err| format!("{err:?}"))?;
        Ok((eng::pageimages::list(&p, page), eng::Frame::of(&p)))
    };
    let (mut images, frame) = read(&e.doc)?;
    let (mut selected, mut info) = (None, None);
    if let Some(op) = op {
        if !eng::permissions(&e.doc).modify {
            return Err("modify_forbidden".into());
        }
        if eng::is_encrypted(&e.doc) {
            return Err("encrypted".into());
        }
        let before = page_state(e);
        let bytes = match &before {
            Some(s) => std::borrow::Cow::Borrowed(&s.bytes),
            None => std::borrow::Cow::Owned(e.doc.save_to_bytes().map_err(|err| format!("{err:?}"))?),
        };
        let (out, placed) = eng::pageimages::apply(&bytes, page, &frame, &images, &op).map_err(|err| err.to_string())?;
        drop(bytes);
        let doc = pdfium.load_pdf_from_byte_vec(out, None).map_err(|err| format!("{err:?}"))?;
        images = read(&doc)?.0;
        e.doc = doc;
        e.fonts.clear();
        e.full_save = true;
        push_undo(e, before);
        e.generation += 1;
        selected = placed.and_then(|m| eng::pageimages::nearest(&images, &m));
        info = Some(info_of(id, e));
    }
    Ok(PageImagesResult { images, selected, info, can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() })
}

/// Champs d'une page ; après une modification, champs touchés et document à jour. `props` : réglages
/// du champ, quand un seul est choisi.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FormEditResult {
    fields: Vec<eng::fill::Field>,
    selected: Vec<i32>,
    props: Option<eng::formedit::FieldProps>,
    /// Codes-barres redessinés qui ne se liront pas.
    unread: Vec<eng::barcode::Unread>,
    info: Option<DocInfo>,
    can_undo: bool,
    can_redo: bool,
}

/// Redessine les codes-barres dont la valeur vient d'être recalculée.
fn draw_barcodes(e: &mut Entry, outcome: &mut eng::formcalc::Outcome) -> Result<(), String> {
    if outcome.barcodes.is_empty() {
        return Ok(());
    }
    if e.barcodes.is_none() {
        let plain = eng::security::plain_bytes(&e.doc).map_err(|err| err.to_string())?;
        e.barcodes = Some(eng::barcode::styles(&plain).map_err(|err| err.to_string())?);
    }
    let styles = e.barcodes.as_ref().unwrap_or_else(|| unreachable!());
    for c in &outcome.barcodes {
        let Some(style) = styles.get(&c.name) else { continue };
        if let Some(problem) = eng::barcode::redraw(&e.doc, c, style).map_err(|err| err.to_string())? {
            outcome.unread.push(eng::barcode::Unread { name: c.name.clone(), problem });
        }
    }
    Ok(())
}

/// Les champs sont écrits par lopdf dans une copie en clair, relue ensuite (annulable).
fn form_edit(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, page: i32, op: Option<eng::formedit::FormOp>, select: Option<i32>) -> Result<FormEditResult, String> {
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    let (mut selected, mut info) = (select.into_iter().collect::<Vec<_>>(), None);
    let mut unread = Vec::new();
    if let Some(op) = op {
        if !eng::permissions(&e.doc).modify {
            return Err("modify_forbidden".into());
        }
        if eng::is_encrypted(&e.doc) {
            return Err("encrypted".into());
        }
        let before = page_state(e);
        let bytes = match &before {
            Some(s) => std::borrow::Cow::Borrowed(&s.bytes),
            None => std::borrow::Cow::Owned(e.doc.save_to_bytes().map_err(|err| format!("{err:?}"))?),
        };
        let frame = eng::Frame::of(&e.doc.pages().get(page).map_err(|err| format!("{err:?}"))?);
        // Le document ouvert ne change qu'une fois tout réussi.
        let (doc, touched, problems) = eng::formedit::edit(pdfium, &bytes, page, &frame, &op).map_err(|err| err.to_string())?;
        drop(bytes);
        e.doc = doc;
        e.fonts.clear();
        e.full_save = true;
        push_undo(e, before);
        e.generation += 1;
        (e.form_scripts, e.barcodes) = (None, None);
        (selected, unread) = (touched, problems);
        info = Some(info_of(id, e));
    }
    let props = match select {
        Some(one) if info.is_none() => {
            let bytes = e.doc.save_to_bytes().map_err(|err| format!("{err:?}"))?;
            eng::formedit::props(&bytes, page, one).map_err(|err| err.to_string())?
        }
        _ => None,
    };
    let fields = {
        let p = e.doc.pages().get(page).map_err(|err| format!("{err:?}"))?;
        eng::fill::fields(&e.doc, &p, page)
    };
    Ok(FormEditResult { fields, selected, props, unread, info, can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() })
}

/// Champs créés par la détection : leur nombre, et ceux de la première page où il y en a. `scan` :
/// rien trouvé, dans des pages numérisées.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct FormDetectResult {
    count: usize,
    /// Pages qui ont reçu des champs.
    pages: usize,
    page: i32,
    fields: Vec<eng::fill::Field>,
    selected: Vec<i32>,
    scan: bool,
    info: Option<DocInfo>,
    can_undo: bool,
    can_redo: bool,
}

fn form_detect(
    pdfium: &'static Pdfium,
    docs: &mut HashMap<u32, Entry>,
    id: u32,
    page: Option<i32>,
    bases: &HashMap<eng::formedit::FieldKind, String>,
    choice: &str,
) -> Result<FormDetectResult, String> {
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    if !eng::permissions(&e.doc).modify {
        return Err("modify_forbidden".into());
    }
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    let mut found = Vec::new();
    let mut scan = true;
    for i in page.map_or(0..e.doc.pages().len(), |p| p..p + 1) {
        let p = e.doc.pages().get(i).map_err(|err| format!("{err:?}"))?;
        // Les champs déjà présents gardent leur place.
        let busy: Vec<[f32; 4]> = eng::fill::fields(&e.doc, &p, i).iter().map(|f| f.rect).collect();
        let list = eng::detect::detect(&p, &busy);
        scan = scan && eng::detect::is_scan(&p);
        if !list.is_empty() {
            found.push((i, eng::Frame::of(&p), list));
        }
    }
    let mut r = FormDetectResult { page: page.unwrap_or(0), scan: scan && found.is_empty(), pages: found.len(), ..Default::default() };
    if !found.is_empty() {
        let before = page_state(e);
        let bytes = match &before {
            Some(s) => std::borrow::Cow::Borrowed(&s.bytes),
            None => std::borrow::Cow::Owned(e.doc.save_to_bytes().map_err(|err| format!("{err:?}"))?),
        };
        let (new, added) = eng::formedit::add_found(&bytes, &found, bases, choice).map_err(|err| err.to_string())?;
        let doc = pdfium.load_pdf_from_byte_vec(new, None).map_err(|err| format!("{err:?}"))?;
        drop(bytes);
        e.doc = doc;
        e.fonts.clear();
        e.full_save = true;
        push_undo(e, before);
        e.generation += 1;
        r.count = added.iter().map(|(_, l)| l.len()).sum();
        if let Some((p, l)) = added.into_iter().next() {
            (r.page, r.selected) = (p, l);
        }
        r.info = Some(info_of(id, e));
    }
    let p = e.doc.pages().get(r.page).map_err(|err| format!("{err:?}"))?;
    r.fields = eng::fill::fields(&e.doc, &p, r.page);
    (r.can_undo, r.can_redo) = (!e.undo.is_empty(), !e.redo.is_empty());
    Ok(r)
}

fn push_undo(e: &mut Entry, before: Option<PageState>) {
    match before {
        Some(s) => {
            e.undo.push(s);
            while e.undo.len() > UNDO_STATES || e.undo.iter().map(|s| s.bytes.len()).sum::<usize>() > UNDO_TOTAL {
                e.undo.remove(0);
            }
        }
        None => e.undo.clear(),
    }
    e.redo.clear();
}

fn ocr(docs: &mut HashMap<u32, Entry>, id: u32, op: OcrOp) -> Result<OcrResult, String> {
    if matches!(op, OcrOp::Languages) {
        return Ok(OcrResult { languages: eng::ocr::languages(), ..Default::default() });
    }
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    if !eng::permissions(&e.doc).modify {
        return Err("modify_forbidden".into());
    }
    let mut r = OcrResult::default();
    match op {
        OcrOp::Languages => unreachable!(),
        OcrOp::Page { page, lang, first, skip_text } => {
            if first {
                let before = page_state(e);
                push_undo(e, before);
            }
            let p = e.doc.pages().get(page).map_err(|err| format!("{err:?}"))?;
            if skip_text && eng::ocr::has_text(&p) {
                r.skipped = true;
            } else {
                let lines = eng::ocr::recognize_page(&p, lang.as_deref()).map_err(|err| err.to_string())?;
                r.words = eng::ocr::add_layer(&e.doc, &p, &mut e.fonts, &lines).map_err(|err| err.to_string())?;
            }
        }
        OcrOp::Finish => {
            e.generation += 1;
            r.info = Some(info_of(id, e));
        }
        OcrOp::Remove => {
            let before = page_state(e);
            let mut n = 0;
            for p in e.doc.pages().iter() {
                n += eng::ocr::remove_layer(&p).map_err(|err| err.to_string())?;
            }
            if n > 0 {
                push_undo(e, before);
                e.generation += 1;
            }
            r.words = n;
            r.info = Some(info_of(id, e));
        }
    }
    r.can_undo = !e.undo.is_empty();
    r.can_redo = !e.redo.is_empty();
    Ok(r)
}

/// Texte ajouté dans le contenu de la page : liste, ajout ou remplacement, suppression ; renvoie les
/// blocs de la page et l'identifiant du bloc écrit.
#[derive(Debug, Serialize)]
struct PageTextResult {
    id: Option<String>,
    blocks: Vec<eng::pagetext::TextBlock>,
}

fn page_text(docs: &mut HashMap<u32, Entry>, doc: u32, page: i32, op: PageTextOp) -> Result<PageTextResult, String> {
    let e = docs.get_mut(&doc).ok_or("document fermé")?;
    let mut p = e.doc.pages().get(page).map_err(|e| format!("{e:?}"))?;
    let id = match op {
        PageTextOp::List => None,
        PageTextOp::Set { id, x, y, text, style } => {
            if !eng::permissions(&e.doc).modify {
                return Err("modify_forbidden".into());
            }
            eng::pagetext::set(&e.doc, &mut p, &mut e.fonts, id.as_deref(), x, y, &text, &style).map_err(|e| e.to_string())?
        }
        PageTextOp::Delete { id } => {
            if !eng::permissions(&e.doc).modify {
                return Err("modify_forbidden".into());
            }
            eng::pagetext::delete(&mut p, &id).map_err(|e| e.to_string())?;
            None
        }
    };
    Ok(PageTextResult { id, blocks: eng::pagetext::list(&p, page) })
}

/// Une autre modification (commentaire, champ, signet) rend les états mémorisés obsolètes : les
/// rétablir l'effacerait.
fn forget_page_history(docs: &mut HashMap<u32, Entry>, doc: u32) {
    if let Some(e) = docs.get_mut(&doc) {
        e.undo.clear();
        e.redo.clear();
    }
}

/// Copie complète du document en mémoire (None : fichier trop gros pour être annulable).
fn page_state(e: &Entry) -> Option<PageState> {
    if std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0) > UNDO_FILE_MAX {
        return None;
    }
    let bytes = e.doc.save_to_bytes().ok()?;
    Some(PageState { bytes, outline: e.outline.clone() })
}

fn restore(pdfium: &'static Pdfium, e: &mut Entry, s: PageState) -> Result<(), String> {
    e.doc = pdfium.load_pdf_from_byte_vec(s.bytes, e.password.as_deref()).map_err(|err| format!("{err:?}"))?;
    e.outline = s.outline;
    e.fonts.clear();
    // Document relu depuis la mémoire : enregistrement complet.
    e.full_save = true;
    Ok(())
}

/// Autre PDF dont on prend des pages.
fn open_source(pdfium: &'static Pdfium, path: &Path, password: Option<&str>) -> Result<PdfDocument<'static>, String> {
    let (src, ..) = load(pdfium, path, password, None, None).map_err(|err| match err {
        eng::OpenError::CertificateRequired | eng::OpenError::Identity(_) => "source_sealed".to_string(),
        eng::OpenError::PasswordRequired | eng::OpenError::WrongPassword => "source_password".to_string(),
        other => format!("source_unreadable: {other}"),
    })?;
    if !eng::permissions(&src).assemble {
        return Err("source_forbidden".into());
    }
    Ok(src)
}

fn page_op(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, op: PageOp) -> Result<PagesResult, String> {
    use eng::pages;
    let e = docs.get_mut(&id).ok_or("document fermé")?;
    let rights = eng::permissions(&e.doc);
    let history = matches!(op, PageOp::Undo | PageOp::Redo);
    if !rights.assemble && !(history && rights.modify) {
        return Err("assemble_forbidden".into());
    }
    let mut map = None;
    match op {
        PageOp::Undo => {
            let prev = e.undo.pop().ok_or("rien à annuler")?;
            if let Some(cur) = page_state(e) {
                e.redo.push(cur);
            }
            restore(pdfium, e, prev)?;
        }
        PageOp::Redo => {
            let next = e.redo.pop().ok_or("rien à rétablir")?;
            if let Some(cur) = page_state(e) {
                e.undo.push(cur);
            }
            restore(pdfium, e, next)?;
        }
        op => {
            let before = page_state(e);
            // Les numéros affichés suivent leurs pages (PDFium les laisse en place).
            let labels = (eng::labels::shown(&e.doc).is_some() && !eng::is_encrypted(&e.doc)).then(|| match &before {
                Some(s) => eng::labels::sections(&s.bytes).ok(),
                None => e.doc.save_to_bytes().ok().and_then(|b| eng::labels::sections(&b).ok()),
            });
            let r = match op {
                PageOp::Rotate { pages, quarters } => pages::rotate(&e.doc, &pages, quarters),
                PageOp::Delete { pages } => pages::delete(&e.doc, &pages).inspect(|_| e.full_save = true),
                PageOp::Move { pages, before } => pages::move_pages(&e.doc, &pages, before),
                PageOp::Crop { pages, margins } => eng::crop::crop(&e.doc, &pages, margins),
                PageOp::InsertBlank { at, width, height } => pages::insert_blank(&e.doc, at, width, height),
                PageOp::InsertFile { at, path, .. } if eng::images::is_image_path(&path) => {
                    // Image : une page de la taille de la page voisine.
                    let near = e.doc.pages().get((at - 1).max(0)).map(|p| (p.width().value, p.height().value)).unwrap_or((595.28, 841.89));
                    let opts = eng::images::ImagePageOptions { size: eng::images::PageSize::Fixed { width: near.0, height: near.1 }, margin: 0.0 };
                    let n = e.doc.pages().len();
                    eng::images::add_image_page(&e.doc, at, &path, &opts).map(|_| (0..n).map(|p| Some(if p >= at { p + 1 } else { p })).collect())
                }
                PageOp::InsertFile { at, path, password, pages: wanted } => {
                    let src = open_source(pdfium, &path, password.as_deref())?;
                    pages::insert_from(&e.doc, &src, wanted.as_deref(), at).map(|(m, _)| m)
                }
                PageOp::Replace { pages: old, path, from, keep_comments } => {
                    let src = if eng::images::is_image_path(&path) {
                        // Image : une page de la taille de celle qu'elle remplace.
                        let first = old.iter().min().copied().unwrap_or(0);
                        let (width, height) = e.doc.pages().get(first).map(|p| (p.width().value, p.height().value)).unwrap_or((595.28, 841.89));
                        let one = pdfium.create_new_pdf().map_err(|err| format!("{err:?}"))?;
                        eng::images::add_image_page(&one, 0, &path, &eng::images::ImagePageOptions { size: eng::images::PageSize::Fixed { width, height }, margin: 0.0 }).map_err(|err| err.to_string())?;
                        one
                    } else {
                        open_source(pdfium, &path, None)?
                    };
                    eng::replace::replace(pdfium, &e.doc, &src, &old, &from, keep_comments).map(|(doc, m)| {
                        e.doc = doc;
                        e.fonts.clear();
                        e.full_save = true;
                        m
                    })
                }
                PageOp::Undo | PageOp::Redo => unreachable!(),
            };
            let r = r.and_then(|m| {
                let moved = m.len() as i32 != e.doc.pages().len() || m.iter().enumerate().any(|(i, n)| *n != Some(i as i32));
                if let Some(old) = labels.flatten().filter(|_| moved) {
                    let bytes = e.doc.save_to_bytes().map_err(|err| anyhow::anyhow!("{err:?}"))?;
                    e.doc = pdfium.load_pdf_from_byte_vec(eng::labels::follow(&bytes, &old, &m)?, None).map_err(|err| anyhow::anyhow!("{err:?}"))?;
                    e.fonts.clear();
                    e.full_save = true;
                }
                Ok(m)
            });
            match r {
                Ok(m) => {
                    match before {
                        Some(s) => {
                            e.undo.push(s);
                            while e.undo.len() > UNDO_STATES || e.undo.iter().map(|s| s.bytes.len()).sum::<usize>() > UNDO_TOTAL {
                                e.undo.remove(0);
                            }
                        }
                        None => e.undo.clear(),
                    }
                    e.redo.clear();
                    if let Some(items) = e.outline.as_mut() {
                        pages::remap_outline(items, &m);
                    }
                    map = Some(m);
                }
                Err(err) => {
                    // Une opération refusée en route peut laisser le document à moitié modifié.
                    if let Some(s) = before {
                        restore(pdfium, e, s)?;
                    }
                    return Err(err.to_string());
                }
            }
        }
    }
    e.generation += 1;
    e.form_scripts = None;
    e.barcodes = None;
    Ok(PagesResult { info: info_of(id, e), map, can_undo: !e.undo.is_empty(), can_redo: !e.redo.is_empty() })
}

/// Une copie hors du document (extraire, diviser, combiner) n'est pas chiffrée : refusée pour un
/// document protégé, qui perdrait sa protection, et sans le droit d'assembler.
fn may_copy_out(doc: &PdfDocument) -> Result<(), String> {
    if eng::is_encrypted(doc) {
        return Err("encrypted".into());
    }
    if !eng::permissions(doc).assemble {
        return Err("assemble_forbidden".into());
    }
    Ok(())
}

/// Document protégé (ou dont la protection est retirée) : enregistré et rouvert.
#[derive(Debug, Serialize)]
struct ProtectResult {
    info: DocInfo,
    save: SaveResult,
}

fn protect_doc(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, protection: Option<eng::security::Protection>, target: Option<PathBuf>) -> Result<ProtectResult, String> {
    use eng::security;
    let e = get(docs, id)?;
    // Changer ou retirer une protection demande tous les droits (mot de passe des droits).
    if !security::full_rights(&e.doc) {
        return Err("owner_required".into());
    }
    if protection.is_none() && !eng::is_encrypted(&e.doc) {
        return Err("not_protected".into());
    }
    let password = protection.as_ref().and_then(|p| p.full_access_password());
    let (info, save) = rewrite_doc(pdfium, docs, id, target, password, None, |plain| match &protection {
        Some(p) => security::protect(&plain, p).map_err(|e| e.to_string()),
        None => Ok(plain),
    })?;
    Ok(ProtectResult { info, save })
}

fn seal_doc(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, sealing: &eng::pubsec::Sealing, target: Option<PathBuf>) -> Result<ProtectResult, String> {
    if !eng::security::full_rights(&get(docs, id)?.doc) {
        return Err("owner_required".into());
    }
    let seal = eng::pubsec::Seal::new(sealing).map_err(|e| e.to_string())?;
    let (info, save) = rewrite_doc(pdfium, docs, id, target, None, Some(&seal), |plain| seal.close(&plain).map_err(|e| e.to_string()))?;
    Ok(ProtectResult { info, save })
}

/// Ouvre un fichier ; protégé par certificat, sa copie de travail, le mot de passe de celle-ci et la protection à
/// remettre. `identity` : celle d'un fichier, sinon celles de Windows.
fn load(pdfium: &'static Pdfium, path: &Path, password: Option<&str>, identity: Option<&eng::certs::Source>, known: Option<&eng::pubsec::Seal>) -> Result<(PdfDocument<'static>, Option<String>, Option<eng::pubsec::Seal>), eng::OpenError> {
    use eng::OpenError as E;
    let sealed = match eng::open_typed(pdfium, path, password.filter(|_| known.is_none())) {
        Ok(doc) => return Ok((doc, password.filter(|_| known.is_none()).map(str::to_string), None)),
        Err(e @ E::CertificateRequired) => e,
        Err(e) => return Err(e),
    };
    let bytes = std::fs::read(path).map_err(|e| E::Other(e.to_string()))?;
    let (work, seal) = eng::pubsec::open(bytes, identity, known).map_err(|e| match e.to_string() {
        m if m == "certificate_required" => sealed,
        m if ["wrong_password", "bad_file", "no_key", "not_found", "cancelled"].iter().any(|k| m.contains(k)) => E::Identity(m),
        _ => E::Other(format!("{e:#}")),
    })?;
    let doc = pdfium.load_pdf_from_byte_vec(work, Some(&seal.password.clone())).map_err(|e| E::Corrupted(format!("{e:?}")))?;
    Ok((doc, Some(seal.password.clone()), Some(seal)))
}

fn write_bytes(target: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    eng::atomic_write(target, |f| {
        use std::io::Write;
        Ok(f.write_all(bytes)?)
    })
}

/// Nom et contenu d'un fichier joint.
fn attachment(e: &Entry, source: &AttachmentSource) -> anyhow::Result<(String, Vec<u8>)> {
    match source {
        AttachmentSource::Document(index) => {
            let name = eng::navigation::attachments(&e.doc).into_iter().find(|a| a.index == *index).map(|a| a.name).unwrap_or_default();
            Ok((name, eng::navigation::attachment_bytes(&e.doc, *index)?))
        }
        AttachmentSource::Comment { page, id } => eng::annotations::file_bytes(&e.doc.pages().get(*page)?, id),
    }
}

/// Fichier mesuré en entier en mémoire, au plus (octets) : le moteur a 4 Go pour tout.
const AUDIT_MAX: u64 = 1 << 30;

/// Mesure le fichier tel qu'il est enregistré.
fn audit_doc(e: &Entry) -> Result<eng::audit::Audit, String> {
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    if std::fs::metadata(&e.path).map_err(|e| e.to_string())?.len() > AUDIT_MAX {
        return Err("too_big".into());
    }
    let bytes = std::fs::read(&e.path).map_err(|e| e.to_string())?;
    eng::audit::audit(&bytes).map_err(|e| format!("{e:#}"))
}

/// Document compressé : enregistré et rouvert, avec les tailles avant et après.
#[derive(Debug, Serialize)]
struct CompressResult {
    info: DocInfo,
    save: SaveResult,
    report: eng::compress::CompressReport,
}

fn compress_doc(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, options: eng::compress::CompressOptions, target: Option<PathBuf>) -> Result<CompressResult, String> {
    let e = get(docs, id)?;
    // Un document chiffré perdrait sa protection : il faut d'abord la retirer.
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    let before = std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0);
    let longest = e.doc.pages().iter().map(|p| p.width().value.max(p.height().value)).fold(0.0f32, f32::max);
    let mut report = eng::compress::CompressReport::default();
    let (info, save) = rewrite_doc(pdfium, docs, id, target, None, None, |plain| {
        let (out, r) = eng::compress::compress(&plain, &options, longest).map_err(|e| e.to_string())?;
        // Rien à gagner (déjà compact) : on n'écrit rien, sauf si un retrait ou le gris a été demandé pour lui-même.
        let asked = options.tags || options.attachments || (options.gray && r.images_recompressed > 0);
        if before > 0 && r.after >= before && !asked {
            return Err("no_gain".into());
        }
        report = r;
        Ok(out)
    })?;
    report.before = before;
    Ok(CompressResult { info, save, report })
}

/// Document nettoyé : enregistré et rouvert, avec ce qui a été retiré.
#[derive(Debug, Serialize)]
struct CleanResult {
    info: DocInfo,
    save: SaveResult,
    report: eng::clean::CleanReport,
}

fn clean_doc(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, options: eng::clean::CleanOptions, target: Option<PathBuf>) -> Result<CleanResult, String> {
    let e = get(docs, id)?;
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    if !eng::permissions(&e.doc).modify {
        return Err("modify_forbidden".into());
    }
    let mut report = eng::clean::CleanReport::default();
    let (info, save) = rewrite_doc(pdfium, docs, id, target, None, None, |plain| {
        let mut plain = plain;
        let (mut hidden, mut layers) = (0, 0);
        if options.hidden_layers {
            (plain, layers) = eng::layers::remove_hidden(pdfium, plain).map_err(|e| e.to_string())?;
        }
        if options.hidden_text {
            (plain, hidden) = eng::clean::remove_hidden_text(pdfium, plain).map_err(|e| e.to_string())?;
        }
        let (out, r) = eng::clean::clean(&plain, &options).map_err(|e| e.to_string())?;
        report = r;
        report.hidden_text = hidden;
        report.hidden_layers = layers;
        Ok(out)
    })?;
    Ok(CleanResult { info, save, report })
}

/// Réécrit le document ouvert : copie en clair (modifications et signets en attente compris)
/// transformée par `transform`, écrite sur place ou sous `target`, puis rouverte avec `password`.
fn rewrite_doc(
    pdfium: &'static Pdfium,
    docs: &mut HashMap<u32, Entry>,
    id: u32,
    target: Option<PathBuf>,
    password: Option<String>,
    seal: Option<&eng::pubsec::Seal>,
    transform: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, String>,
) -> Result<(DocInfo, SaveResult), String> {
    let e = get(docs, id)?;
    let same_file = target.as_ref().map(|t| same_path(t, &e.path)).unwrap_or(true);
    let target = target.unwrap_or_else(|| e.path.clone());
    if same_file && eng::file_mtime(&e.path) != e.mtime {
        return Err("file_changed".into());
    }
    let plain = with_pending(e, eng::security::plain_bytes(&e.doc).map_err(|e| e.to_string())?, false)?;
    let bytes = transform(plain)?;
    write_and_reopen(pdfium, docs, id, target, password, seal, &bytes)
}

/// D'où chercher des réponses à relier : dans un document signé et complété, seulement parmi ce qui vient d'être ajouté.
fn replies_from(e: &Entry, incremental: bool) -> u64 {
    if incremental && signature_count(&e.doc) > 0 { std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0) } else { 0 }
}

/// Ce que PDFium n'écrit pas : liens des réponses, puis signets en attente (fichier temporaire, aussitôt effacé).
/// `incremental` : `plain` est le fichier d'origine complété.
fn with_pending(e: &Entry, plain: Vec<u8>, incremental: bool) -> Result<Vec<u8>, String> {
    let mut plain = eng::threads::complete(plain, e.password.as_deref(), replies_from(e, incremental));
    if let Some(items) = &e.outline {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!("pdfreader-{}-{nonce}.pdf", std::process::id()));
        let r = std::fs::write(&tmp, &plain).map_err(|e| e.to_string()).and_then(|_| eng::outline::write(&tmp, items, &frames(&e.doc)).map_err(|e| e.to_string())).and_then(|_| std::fs::read(&tmp).map_err(|e| e.to_string()));
        let _ = std::fs::remove_file(&tmp);
        plain = r?;
    }
    Ok(plain)
}

/// Écrit `bytes` dans `target`, puis rouvre le document depuis ce fichier.
fn write_and_reopen(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, target: PathBuf, password: Option<String>, seal: Option<&eng::pubsec::Seal>, bytes: &[u8]) -> Result<(DocInfo, SaveResult), String> {
    let e = get(docs, id)?;
    write_bytes(&target, bytes).map_err(|err| if err.to_string().contains("os error 32") || err.to_string().contains("os error 5") { "file_locked".to_string() } else { err.to_string() })?;
    let (generation, old_fingerprint, layers) = (e.generation + 1, e.fingerprint.clone(), e.layers.carried());
    let (doc, password, seal) = load(pdfium, &target, password.as_deref(), None, seal).map_err(|e| e.to_string())?;
    let fingerprint = eng::fingerprint(&target).map_err(|e| e.to_string())?;
    let entry = Entry {
        doc,
        path: target.clone(),
        password,
        seal,
        mtime: eng::file_mtime(&target),
        generation,
        fingerprint: fingerprint.clone(),
        outline: None,
        form_scripts: None,
        barcodes: None,
        undo: Vec::new(),
        redo: Vec::new(),
        full_save: false, scrub: false,
        fonts: Default::default(),
        scans: Default::default(),
        edited: false,
        layers,
    };
    let info = info_of(id, &entry);
    docs.insert(id, entry);
    Ok((info, SaveResult { path: target.display().to_string(), bytes: bytes.len() as u64, generation, fingerprint, old_fingerprint }))
}

/// Fichier d'un document tel qu'il est enregistré.
fn saved_file(docs: &HashMap<u32, Entry>, id: u32) -> Result<(&Entry, Vec<u8>), String> {
    let e = get(docs, id)?;
    if eng::file_mtime(&e.path) != e.mtime {
        return Err("file_changed".into());
    }
    if std::fs::metadata(&e.path).is_ok_and(|m| m.len() > eng::outline::MAX_FILE_BYTES) {
        return Err("file_too_big".into());
    }
    let bytes = std::fs::read(&e.path).map_err(|e| e.to_string())?;
    Ok((e, bytes))
}

/// Ce que valent les signatures du fichier enregistré (les modifications en cours n'y sont pas).
fn signatures(pdfium: &'static Pdfium, docs: &HashMap<u32, Entry>, id: u32) -> Result<Vec<eng::signatures::Report>, String> {
    let (e, bytes) = saved_file(docs, id)?;
    if e.seal.is_some() {
        return Err("sealed".into());
    }
    let pages = pdfium.load_pdf_from_byte_slice(&bytes, e.password.as_deref()).map_err(|e| e.to_string())?.pages().len();
    eng::signatures::check(&bytes, e.password.as_deref(), usize::try_from(pages).unwrap_or(0)).map_err(|e| e.to_string())
}

/// Signe avec un certificat : modifications et signets en attente compris, enregistré et rouvert.
/// Le fichier est complété, pas réécrit : les signatures précédentes restent valides.
fn sign_doc(pdfium: &'static Pdfium, docs: &mut HashMap<u32, Entry>, id: u32, req: &SignRequest, (picture, text): (&[u8], &[u8]), target: Option<PathBuf>) -> Result<ProtectResult, String> {
    let e = get(docs, id)?;
    let same_file = target.as_ref().map(|t| same_path(t, &e.path)).unwrap_or(true);
    let target = target.unwrap_or_else(|| e.path.clone());
    if same_file && eng::file_mtime(&e.path) != e.mtime {
        return Err("file_changed".into());
    }
    if eng::is_encrypted(&e.doc) {
        return Err("encrypted".into());
    }
    if e.full_save && signature_count(&e.doc) > 0 {
        return Err("breaks_signature".into());
    }
    if std::fs::metadata(&e.path).is_ok_and(|m| m.len() > eng::outline::MAX_FILE_BYTES) {
        return Err("file_too_big".into());
    }
    // L'identité d'abord : un mauvais mot de passe se sait tout de suite.
    let signer = eng::certs::open(&req.source).map_err(|e| e.to_string())?;
    let who = signer.identity();
    if let Some(p) = who.problem {
        return Err(p.into());
    }
    let frame = eng::Frame::of(&e.doc.pages().get(req.page).map_err(|_| "bad_page")?);
    let base = |incremental: bool| {
        let mut b = Vec::new();
        e.doc.save_to_writer_with_flags(&mut b, if incremental { 1 } else { 0 }).map_err(|e| format!("{e:?}"))?;
        with_pending(e, b, incremental)
    };
    let sign = eng::sign::Request {
        page: req.page,
        frame,
        field: req.field,
        rect: req.rect,
        name: &who.name,
        reason: &req.reason,
        location: &req.location,
        lines: &req.lines,
        text_image: (!text.is_empty()).then_some(text),
        picture: (!picture.is_empty()).then_some(picture),
        certify: req.certify,
    };
    let room = signer.room() + req.timestamp.as_ref().map_or(0, |_| eng::stamp::ROOM);
    let cms = |parts: &[&[u8]]| {
        let cms = signer.sign(parts)?;
        req.timestamp.as_deref().map_or(Ok(cms.clone()), |url| eng::stamp::add(&cms, url))
    };
    let run = |base: &[u8]| eng::sign::sign(base, &sign, room, &cms).map_err(|e| e.to_string());
    let bytes = match base(!e.full_save).and_then(|b| run(&b)) {
        // Fichier abîmé que PDFium a su réparer : réécrit proprement avant d'être signé.
        Err(m) if m.contains("unreadable") && signature_count(&e.doc) == 0 => run(&base(false)?)?,
        r => r?,
    };
    // Relu avant de remplacer quoi que ce soit.
    let same = pdfium.load_pdf_from_byte_slice(&bytes, None).is_ok_and(|d| d.pages().len() == e.doc.pages().len() && signature_count(&d) == signature_count(&e.doc) + 1);
    if !same {
        return Err("le document signé ne se relit pas".into());
    }
    // Des modifications en attente, écrites avec la signature, peuvent dépasser ce que l'auteur permet.
    if certified(&e.doc) && std::fs::read(&e.path).is_ok_and(|before| eng::signatures::breaks_certification(&before, &bytes, None)) {
        return Err("breaks_certification".into());
    }
    let (info, save) = write_and_reopen(pdfium, docs, id, target, None, None, &bytes)?;
    Ok(ProtectResult { info, save })
}

/// Image écrite : chemin final (renommé si le fichier existait) et dimensions.
#[derive(Debug, Serialize)]
struct ExportedImage {
    path: String,
    #[serde(flatten)]
    result: eng::export::ImageResult,
}

/// Le chemin s'il est libre, sinon « nom (2).ext », « nom (3).ext »…
fn free_file(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let dir = p.parent().unwrap_or(Path::new("."));
    (2..).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|c| !c.exists()).unwrap()
}

/// Nom libre dans `folder` : « nom.pdf », sinon « nom (2).pdf »…
fn free_name(folder: &Path, stem: &str) -> PathBuf {
    let mut p = folder.join(format!("{stem}.pdf"));
    let mut n = 2;
    while p.exists() {
        p = folder.join(format!("{stem} ({n}).pdf"));
        n += 1;
    }
    p
}

fn split(pdfium: &'static Pdfium, e: &Entry, per_file: i32, folder: &Path) -> Result<Vec<String>, String> {
    may_copy_out(&e.doc)?;
    if !folder.is_dir() {
        return Err("dossier introuvable".into());
    }
    let ranges = eng::pages::split_ranges(e.doc.pages().len(), per_file);
    if ranges.len() > 1000 {
        return Err("trop de fichiers".into());
    }
    let stem = e.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Document".into());
    let mut written = Vec::new();
    for (k, (a, b)) in ranges.iter().enumerate() {
        let target = free_name(folder, &format!("{stem} - partie {}", k + 1));
        let pages: Vec<i32> = (*a..=*b).collect();
        eng::pages::extract(pdfium, &e.doc, &pages, &target).map_err(|e| e.to_string())?;
        written.push(target.display().to_string());
    }
    Ok(written)
}

fn combine(pdfium: &'static Pdfium, sources: &[PathBuf], target: &Path, image_page: &eng::images::ImagePageOptions) -> Result<i32, String> {
    if sources.is_empty() || sources.len() > 500 {
        return Err("aucun fichier".into());
    }
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let out = pdfium.create_new_pdf().map_err(|e| format!("{e:?}"))?;
    let mut prefs_from: Option<PdfDocument> = None;
    for p in sources {
        let at = out.pages().len();
        if eng::images::is_image_path(p) {
            eng::images::add_image_page(&out, at, p, image_page).map_err(|err| format!("image_unreadable: {} ({err})", name(p)))?;
            continue;
        }
        let d = eng::open_typed(pdfium, p, None).map_err(|err| match err {
            eng::OpenError::PasswordRequired | eng::OpenError::CertificateRequired => format!("encrypted: {}", name(p)),
            other => format!("source_unreadable: {} ({other})", name(p)),
        })?;
        may_copy_out(&d).map_err(|err| format!("{err}: {}", name(p)))?;
        if !d.pages().is_empty() {
            eng::pages::insert_from(&out, &d, None, at).map_err(|e| e.to_string())?;
        }
        // Préférences d'affichage reprises du premier PDF.
        if prefs_from.is_none() {
            prefs_from = Some(d);
        }
    }
    if let Some(first) = &prefs_from {
        unsafe { raw_bindings().FPDF_CopyViewerPreferences(out.raw_handle(), first.raw_handle()) };
    }
    eng::save(&out, target, false).map_err(|e| e.to_string())?;
    Ok(out.pages().len())
}

/// Fichier d'une série à numéroter.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct NumberedFile {
    pages: i32,
    /// Signé : la copie numérotée n'aura plus de signature valable.
    signed: bool,
    /// Copie écrite.
    path: Option<String>,
}

fn number_file(pdfium: &'static Pdfium, path: &Path, numbering: Option<(eng::bates::Bates, PathBuf)>) -> Result<NumberedFile, String> {
    let doc = eng::open_typed(pdfium, path, None).map_err(|e| match e {
        eng::OpenError::PasswordRequired | eng::OpenError::CertificateRequired => "encrypted".to_string(),
        other => format!("unreadable: {other}"),
    })?;
    may_copy_out(&doc)?;
    if !eng::permissions(&doc).modify {
        return Err("modify_forbidden".into());
    }
    let mut r = NumberedFile { pages: doc.pages().len(), signed: signature_count(&doc) > 0, path: None };
    let Some((config, folder)) = numbering else { return Ok(r) };
    if !folder.is_dir() {
        return Err("folder_missing".into());
    }
    eng::bates::apply(&doc, &mut eng::pagetext::FontCache::new(), &config).map_err(|e| e.to_string())?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Document".into());
    let target = free_name(&folder, &stem);
    eng::save(&doc, &target, false).map_err(|e| e.to_string())?;
    r.path = Some(target.display().to_string());
    Ok(r)
}

/// Résultats gardés, au plus, pour un lot de pages d'un fichier du dossier.
const FOUND_PER_BATCH: usize = 200;

/// Résultats d'un lot de pages d'un fichier du dossier.
#[derive(Debug, Serialize)]
struct FoundInFile {
    pages: i32,
    #[serde(flatten)]
    batch: eng::navigation::SnippetBatch,
}

fn find_in_file(pdfium: &'static Pdfium, open: &mut Option<(PathBuf, PdfDocument<'static>)>, path: PathBuf, from: i32, count: i32, query: &str, (match_case, whole_word): (bool, bool)) -> Result<FoundInFile, String> {
    // Fichier « qui fait tomber le moteur » des tests de bout en bout.
    if path.ends_with("arrete-le-moteur.pdf") && std::env::var("PDFREADER_E2E").is_ok() {
        std::process::abort();
    }
    if open.as_ref().is_none_or(|(p, _)| *p != path) {
        *open = None;
        let doc = eng::open_typed(pdfium, &path, None).map_err(|e| match e {
            eng::OpenError::PasswordRequired | eng::OpenError::CertificateRequired => "encrypted".to_string(),
            other => format!("unreadable: {other}"),
        })?;
        *open = Some((path, doc));
    }
    let Some((_, doc)) = open else { return Err("unreadable".into()) };
    let pages = doc.pages().len();
    let batch = eng::navigation::search_snippets(doc, from, count, query, match_case, whole_word, eng::navigation::MAX_SNIPPET_HITS - FOUND_PER_BATCH).map_err(|e| format!("unreadable: {e}"));
    if from.saturating_add(count) >= pages || batch.is_err() {
        *open = None;
    }
    Ok(FoundInFile { pages, batch: batch? })
}

fn create(pdfium: &'static Pdfium, content: NewContent, data: Vec<u8>, target: &Path) -> Result<Created, String> {
    let fail = |e: anyhow::Error| e.to_string();
    let empty = || pdfium.create_new_pdf().map_err(|e| format!("{e:?}"));
    let mut missing = 0;
    let doc = match content {
        NewContent::Blank { count, width, height } => {
            let doc = empty()?;
            eng::create::blank_pages(&doc, count, width, height).map_err(fail)?;
            doc
        }
        NewContent::Text { text, page } => {
            let r = eng::create::text_pdf(&text, &page).map_err(fail)?;
            missing = r.missing;
            pdfium.load_pdf_from_byte_vec(r.bytes, None).map_err(|e| format!("{e:?}"))?
        }
        NewContent::Image { page } => {
            let doc = empty()?;
            eng::images::add_image_bytes(&doc, 0, data, &page).map_err(|e| format!("image_unreadable: {e}"))?;
            doc
        }
    };
    // Accès refusé : le fichier à remplacer est ouvert ailleurs.
    eng::save(&doc, target, false).map_err(fail).map_err(|m| if m.contains("os error 32") || m.contains("os error 5") { "file_locked".to_string() } else { m })?;
    Ok(Created { pages: doc.pages().len() as usize, missing })
}

fn frames(doc: &PdfDocument) -> Vec<eng::Frame> {
    doc.pages().iter().map(|p| eng::Frame::of(&p)).collect()
}

/// Signets en attente, présentés comme ceux lus dans le fichier.
fn outline_as_bookmarks(items: &[eng::outline::OutlineItem]) -> Vec<eng::Bookmark> {
    items
        .iter()
        .map(|i| eng::Bookmark {
            title: i.title.clone(),
            action: match (&i.uri, i.page) {
                (Some(u), _) => eng::LinkAction::Uri { uri: u.clone() },
                (None, p) if p >= 0 => eng::LinkAction::Goto { page: p, top: i.top },
                _ => eng::LinkAction::None,
            },
            children: outline_as_bookmarks(&i.children),
        })
        .collect()
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

