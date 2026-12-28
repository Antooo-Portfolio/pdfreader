// PDFReader : application de bureau. Coquille Tauri : commandes, protocole des tuiles, base locale.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod db;
mod engine;
mod folder;
mod host;
mod protocol;
mod office;
mod printer;
mod webpage;
mod scan;
mod spelling;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use engine::{AnnotOp, AttachmentSource, CertOp, DocInfo, Engine, NewContent, OcrOp, ScanOp, PageOp, PageTextOp, RedactArea, Request, SaveResult, SignRequest, StampOp, TextEditOp, OfficeStep};
use pdfreader_engine::OpenError;
use serde_json::Value;
use tauri::http::Response;
use tauri::{AppHandle, Emitter, Manager, State};

/// Fichiers .pdf passés en argument (double-clic, « Ouvrir avec »).
fn pdf_args(args: impl IntoIterator<Item = String>, cwd: &Path) -> Vec<String> {
    args.into_iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(|a| {
            let p = PathBuf::from(&a);
            if p.is_absolute() { p } else { cwd.join(p) }
        })
        .filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false))
        .map(|p| p.display().to_string())
        .collect()
}

fn author_name() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "Utilisateur".into())
}

// ------------------------------------------------------------------ commandes

#[tauri::command]
fn get_launch_files() -> Vec<String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    pdf_args(std::env::args(), &cwd)
}

#[tauri::command]
async fn doc_open(path: String, password: Option<String>, identity: Option<pdfreader_engine::certs::Source>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<DocInfo, OpenError> {
    let (mut r, thumbnail) = engine.open(PathBuf::from(&path), None, password, identity).await?;
    let _ = db.touch(&r.info.fingerprint, &r.info.path, &r.info.name, r.size, r.info.page_count, &thumbnail);
    r.info.view_state = db.view_state(&r.info.fingerprint);
    Ok(r.info)
}

#[tauri::command]
async fn doc_text_layer(doc: u32, page: i32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::TextLayer { doc, page }).await
}

#[tauri::command]
async fn doc_reading(doc: u32, page: i32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Reading { doc, page }).await
}

/// Nom d'auteur des commentaires : préférence « author », sinon le nom de session Windows.
fn comment_author(db: &db::Db) -> String {
    db.preferences()
        .ok()
        .and_then(|p| p.get("author").and_then(|v| v.as_str()).map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(100).collect())
        .unwrap_or_else(author_name)
}

#[tauri::command]
async fn doc_annotations(doc: u32, page: i32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Annot { doc, page, op: AnnotOp::List }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn annot_add_markup(
    doc: u32,
    page: i32,
    kind: String,
    rects: Vec<[f32; 4]>,
    color: [u8; 3],
    opacity: f32,
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Markup { kind, rects, color, opacity, author } }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn annot_add_note(
    doc: u32,
    page: i32,
    x: f32,
    y: f32,
    contents: String,
    color: [u8; 3],
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Note { x, y, contents, color, author } }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn annot_add_shape(
    doc: u32,
    page: i32,
    kind: String,
    points: Vec<[f32; 2]>,
    color: [u8; 3],
    opacity: f32,
    width: f32,
    fill: Option<[u8; 3]>,
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Shape { kind, points, color, opacity, width, fill, author } }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn annot_add_stamp(
    doc: u32,
    page: i32,
    x: f32,
    y: f32,
    preset: String,
    label: String,
    subtitle: Option<String>,
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Stamp { x, y, preset, label, subtitle, author } }).await
}

/// Tampons personnalisés gardés sur cet ordinateur.
const STAMPS_MAX: usize = 100;

#[tauri::command]
fn stamp_list(db: State<'_, db::Db>) -> Result<Vec<db::CustomStamp>, String> {
    db.stamps().map_err(|e| e.to_string())
}

/// Ajoute (identifiant vide) ou modifie un tampon personnalisé ; renvoie son identifiant.
#[tauri::command]
fn stamp_save(mut stamp: db::CustomStamp, db: State<'_, db::Db>) -> Result<String, String> {
    let l = &stamp.look;
    if l.text.trim().is_empty() || l.text.chars().count() > 200 || l.details.chars().count() > 1000 || !l.size.is_finite() || stamp.id.len() > 64 {
        return Err("valeur refusée".into());
    }
    if let Some(image) = &stamp.image {
        if image.len() > 4_000_000 {
            return Err("image trop lourde".into());
        }
        if !decode_png_data_url(image)?.starts_with(b"\x89PNG") {
            return Err("ce n'est pas une image PNG".into());
        }
    }
    if stamp.id.is_empty() {
        if db.stamps().map_err(|e| e.to_string())?.len() >= STAMPS_MAX {
            return Err("too_many_stamps".into());
        }
        stamp.id = uuid::Uuid::new_v4().to_string();
    }
    db.set_stamp(&stamp).map_err(|e| e.to_string())?;
    Ok(stamp.id)
}

#[tauri::command]
fn stamp_delete(id: String, db: State<'_, db::Db>) -> Result<(), String> {
    db.delete_stamp(&id).map_err(|e| e.to_string())
}

/// Pose un tampon personnalisé centré en (`x`, `y`). `text` et `details` : ses textes, champs (nom,
/// date…) déjà remplis ; le reste vient du tampon enregistré.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn annot_add_custom_stamp(
    doc: u32,
    page: i32,
    x: f32,
    y: f32,
    id: String,
    text: String,
    details: String,
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let stamp = db.stamps().map_err(|e| e.to_string())?.into_iter().find(|s| s.id == id).ok_or("tampon introuvable")?;
    let png = stamp.image.as_deref().map(decode_png_data_url).transpose()?.unwrap_or_default();
    let look = pdfreader_engine::fill::StampLook { text, details, ..stamp.look };
    let author = comment_author(&db);
    let (v, _) = engine.call(Request::Annot { doc, page, op: AnnotOp::CustomStamp { x, y, look, author } }, png).await.map_err(engine::Fail::message)?;
    Ok(v)
}

#[tauri::command]
async fn annot_reply(doc: u32, page: i32, parent: String, contents: String, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Reply { parent, contents, author } }).await
}

#[tauri::command]
async fn annot_react(doc: u32, page: i32, parent: String, reaction: String, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::React { parent, reaction, author } }).await
}

/// Commentaires lus ? `keys` les décrit ; seule leur empreinte est comparée et gardée.
#[tauri::command]
fn comments_read(keys: Vec<String>, db: State<'_, db::Db>) -> Result<Value, String> {
    let (since, read) = db.comment_reads(&keys).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "since": since, "read": read }))
}

#[tauri::command]
fn comments_set_read(keys: Vec<String>, read: bool, db: State<'_, db::Db>) -> Result<(), String> {
    db.set_comment_reads(&keys, read).map_err(|e| e.to_string())
}

#[tauri::command]
async fn annot_set_status(doc: u32, page: i32, id: String, status: Option<String>, marked: Option<bool>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Status { id, status, marked, author } }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn annot_add_ink(
    doc: u32,
    page: i32,
    strokes: Vec<Vec<[f32; 2]>>,
    color: [u8; 3],
    opacity: f32,
    width: f32,
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Ink { strokes, color, opacity, width, author } }).await
}

#[tauri::command]
async fn annot_update(doc: u32, page: i32, id: String, patch: pdfreader_engine::annotations::AnnotPatch, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Update { id, patch } }).await
}

#[tauri::command]
async fn annot_delete(doc: u32, page: i32, id: String, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Delete { id } }).await
}

#[tauri::command]
async fn doc_fields(doc: u32, page: i32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Fields { doc, page }).await
}

#[tauri::command]
async fn field_set(doc: u32, page: i32, index: i32, input: pdfreader_engine::fill::FieldInput, scripts: bool, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::SetField { doc, page, index, input, scripts }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn fill_add_text(
    doc: u32,
    page: i32,
    x: f32,
    y: f32,
    text: String,
    size: f32,
    color: [u8; 3],
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Text { x, y, text, size, color, author } }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn fill_add_mark(
    doc: u32,
    page: i32,
    x: f32,
    y: f32,
    size: f32,
    cross: bool,
    color: [u8; 3],
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::Mark { x, y, size, cross, color, author } }).await
}

/// Zone de texte encadrée ; avec `anchor`, légende reliée au point désigné.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn fill_add_textbox(
    doc: u32,
    page: i32,
    rect: [f32; 4],
    text: String,
    size: f32,
    color: [u8; 3],
    filled: bool,
    anchor: Option<[f32; 2]>,
    engine: State<'_, Engine>,
    db: State<'_, db::Db>,
) -> Result<Value, String> {
    let author = comment_author(&db);
    engine.ask(Request::Annot { doc, page, op: AnnotOp::TextBox { rect, text, size, color, filled, anchor, author } }).await
}

/// Pose la signature (ou les initiales) mémorisée dans le rectangle donné.
#[tauri::command]
async fn fill_add_signature(doc: u32, page: i32, rect: [f32; 4], kind: String, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let sig = db.signature(&kind).map_err(|e| e.to_string())?.ok_or("aucune signature enregistrée")?;
    let png = decode_png_data_url(&sig.data)?;
    let author = comment_author(&db);
    let (v, _) = engine.call(Request::Annot { doc, page, op: AnnotOp::Image { rect, kind, author } }, png).await.map_err(engine::Fail::message)?;
    Ok(v)
}

fn decode_png_data_url(data: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    let b64 = data.strip_prefix("data:image/png;base64,").ok_or("format de signature inattendu")?;
    base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| e.to_string())
}

#[tauri::command]
fn signature_get(kind: String, db: State<'_, db::Db>) -> Result<Option<db::Signature>, String> {
    db.signature(&kind).map_err(|e| e.to_string())
}

#[tauri::command]
fn signature_set(kind: String, method: String, data: String, font: Option<String>, db: State<'_, db::Db>) -> Result<(), String> {
    if !matches!(kind.as_str(), "signature" | "initials") || !matches!(method.as_str(), "typed" | "drawn" | "image") {
        return Err("valeur refusée".into());
    }
    // Vérifie que c'est bien un PNG lisible et de taille raisonnable avant de l'enregistrer.
    if data.len() > 4_000_000 {
        return Err("image trop lourde".into());
    }
    let png = decode_png_data_url(&data)?;
    if !png.starts_with(b"\x89PNG") {
        return Err("ce n'est pas une image PNG".into());
    }
    db.set_signature(&kind, &method, &data, font.as_deref()).map_err(|e| e.to_string())
}

#[tauri::command]
fn signature_delete(kind: String, db: State<'_, db::Db>) -> Result<(), String> {
    db.delete_signature(&kind).map_err(|e| e.to_string())
}

/// Dossier de données de cette session.
struct DataDir(PathBuf);

fn recovery_dir(data: &DataDir) -> PathBuf {
    data.0.join("recovery")
}

fn remove_files(files: Vec<String>) {
    for f in files {
        // Peut échouer si le fichier est encore ouvert : il sera supprimé au prochain démarrage.
        let _ = std::fs::remove_file(f);
    }
}

/// Copie de récupération des modifications non enregistrées d'un document ouvert.
#[tauri::command]
async fn recovery_snapshot(doc: u32, path: String, fingerprint: String, engine: State<'_, Engine>, db: State<'_, db::Db>, data: State<'_, DataDir>) -> Result<(), String> {
    let dir = recovery_dir(&data);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(format!("{}.pdf", uuid::Uuid::new_v4()));
    engine.ask::<u64>(Request::Snapshot { doc, target: target.clone() }).await?;
    let old = db.add_snapshot(&fingerprint, &path, &target.display().to_string()).map_err(|e| e.to_string())?;
    remove_files(old);
    Ok(())
}

/// Le document a été enregistré ou fermé volontairement : ses copies ne servent plus.
#[tauri::command]
fn recovery_clear(path: String, db: State<'_, db::Db>) -> Result<(), String> {
    remove_files(db.remove_snapshots(None, Some(&path)).map_err(|e| e.to_string())?);
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RecoveryItem {
    id: String,
    original_path: String,
    name: String,
    created_at: i64,
}

/// Copies laissées par une fermeture inattendue (plantage, coupure de courant).
#[tauri::command]
fn recovery_list(db: State<'_, db::Db>) -> Result<Vec<RecoveryItem>, String> {
    let mut out = Vec::new();
    for (id, original, snapshot, created_at) in db.snapshots().map_err(|e| e.to_string())? {
        if !Path::new(&snapshot).exists() {
            let _ = db.remove_snapshots(Some(&id), None);
            continue;
        }
        let name = Path::new(&original).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Document".into());
        out.push(RecoveryItem { id, original_path: original, name, created_at });
    }
    Ok(out)
}

/// Rouvre une copie de récupération à la place du document d'origine : Ctrl+S l'enregistrera
/// sous le chemin d'origine.
#[tauri::command]
async fn recovery_restore(id: String, password: Option<String>, identity: Option<pdfreader_engine::certs::Source>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<DocInfo, OpenError> {
    let (original, snapshot) = db
        .snapshots()
        .map_err(|e| OpenError::Other(e.to_string()))?
        .into_iter()
        .find(|s| s.0 == id)
        .map(|s| (s.1, s.2))
        .ok_or(OpenError::NotFound)?;
    let (mut r, _) = engine.open(PathBuf::from(&snapshot), Some(PathBuf::from(&original)), password, identity).await?;
    r.info.view_state = db.view_state(&r.info.fingerprint);
    Ok(r.info)
}

#[tauri::command]
fn recovery_discard(id: String, db: State<'_, db::Db>) -> Result<(), String> {
    remove_files(db.remove_snapshots(Some(&id), None).map_err(|e| e.to_string())?);
    Ok(())
}

#[tauri::command]
fn pref_reset(db: State<'_, db::Db>) -> Result<(), String> {
    db.reset_preferences().map_err(|e| e.to_string())
}

#[tauri::command]
async fn printer_sheet(name: String) -> Result<Option<[f32; 2]>, String> {
    tauri::async_runtime::spawn_blocking(move || pdfreader_engine::print_win::sheet_size(&name)).await.map_err(|e| e.to_string())
}

/// Documents légaux installés avec l'application : contrat de licence, mentions des composants
/// tiers (texte complet ou résumé JSON). Liste fermée de fichiers.
#[tauri::command]
fn legal_document(name: String, app: AppHandle) -> Result<String, String> {
    let file = match name.as_str() {
        "licence" => "LICENCE.txt",
        "notices" => "THIRD-PARTY-NOTICES.txt",
        "summary" => "third-party.json",
        _ => return Err("document inconnu".into()),
    };
    let mut candidates = Vec::new();
    if let Ok(r) = app.path().resource_dir() {
        candidates.push(r.join(file));
    }
    // Développement : fichiers du dépôt.
    if let Some(root) = repo_root() {
        candidates.push(root.join("apps").join("desktop").join("src-tauri").join("legal").join(file));
    }
    let path = candidates.into_iter().find(|p| p.exists()).ok_or("document introuvable")?;
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

#[derive(serde::Serialize)]
struct AppInfo {
    name: String,
    version: String,
    pdfium: String,
    data_dir: String,
    /// Installée par le Microsoft Store : c'est lui qui la met à jour.
    store: bool,
}

/// L'application tourne-t-elle depuis un paquet MSIX (Microsoft Store) ?
fn from_store() -> bool {
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    if e2e_enabled() {
        return std::env::var("PDFREADER_E2E_STAGE").is_ok_and(|s| s == "store");
    }
    let mut n = 0u32;
    let said = unsafe { GetCurrentPackageFullName(&mut n, None) };
    said != APPMODEL_ERROR_NO_PACKAGE && packaged_beside_exe()
}

/// Lancée par une application du Store, PDFReader hérite de son identité : seul un paquet qui le contient compte.
fn packaged_beside_exe() -> bool {
    std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("AppxManifest.xml").exists())).unwrap_or(false)
}

#[tauri::command]
fn app_info(app: AppHandle, data: State<'_, DataDir>) -> AppInfo {
    let build = env!("PDFIUM_BUILD");
    let pdfium_version = if build.is_empty() { "intégré".to_string() } else { format!("chromium/{build}") };
    AppInfo {
        name: app.package_info().name.clone(),
        version: app.package_info().version.to_string(),
        pdfium: pdfium_version,
        data_dir: data.0.display().to_string(),
        store: from_store(),
    }
}

/// Ouvre une page des Paramètres de Windows (liste fermée : applications par défaut, imprimantes).
#[tauri::command]
fn open_settings(page: String) -> Result<(), String> {
    let uri = match page.as_str() {
        "defaultapps" => "ms-settings:defaultapps",
        "printers" => "ms-settings:printers",
        _ => return Err("page inconnue".into()),
    };
    shell_open(uri)
}

// ------------------------------------------------------------------ mises à jour (sur consentement)
//
// Aucune connexion n'a lieu sans l'accord de l'utilisateur : l'interface n'appelle `update_check`
// que s'il a accepté la vérification automatique ou s'il clique « Rechercher des mises à jour ».
// Le fichier téléchargé est vérifié avec la clé publique Ed25519 de tauri.conf.json avant d'être
// lancé (signature Tauri, indépendante de la signature Authenticode, que nous n'avons pas).

/// Mise à jour trouvée, en attente d'installation.
#[derive(Default)]
struct PendingUpdate(Mutex<Option<tauri_plugin_updater::Update>>);

#[derive(serde::Serialize)]
struct UpdateInfo {
    version: String,
    notes: Option<String>,
    date: Option<String>,
}

fn updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    use tauri_plugin_updater::UpdaterExt;
    let b = app.updater_builder().timeout(std::time::Duration::from_secs(30));
    b.build().map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_check(app: AppHandle, pending: State<'_, PendingUpdate>) -> Result<Option<UpdateInfo>, String> {
    if from_store() {
        return Ok(None);
    }
    let found = updater(&app)?.check().await.map_err(|e| e.to_string())?;
    let info = found.as_ref().map(|u| UpdateInfo { version: u.version.clone(), notes: u.body.clone(), date: u.date.map(|d| d.to_string()) });
    *pending.0.lock().unwrap() = found;
    Ok(info)
}

/// Télécharge, vérifie la signature et lance l'installeur (mode passif), puis redémarre.
/// Émet « update-progress » { done, total }.
#[tauri::command]
async fn update_install(app: AppHandle, pending: State<'_, PendingUpdate>) -> Result<(), String> {
    let update = pending.0.lock().unwrap().take().ok_or("aucune mise à jour en attente")?;
    let mut done = 0u64;
    let progress = app.clone();
    update
        .download_and_install(
            move |chunk, total| {
                done += chunk as u64;
                let _ = progress.emit("update-progress", serde_json::json!({ "done": done, "total": total }));
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    app.restart();
}

#[tauri::command]
async fn printers() -> Result<Vec<pdfreader_engine::print_win::PrinterInfo>, String> {
    // L'énumération peut être lente (imprimantes réseau) : hors du fil de l'interface.
    tauri::async_runtime::spawn_blocking(pdfreader_engine::print_win::printers).await.map_err(|e| e.to_string())
}

/// Imprime ; renvoie le nombre de pages envoyées. Émet « print-progress » { done, total }.
/// Erreurs typées : `print_forbidden`, `print_cancelled`, `print_busy`.
#[tauri::command]
async fn doc_print(doc: u32, mut options: pdfreader_engine::print_win::PrintOptions, app: AppHandle, engine: State<'_, Engine>) -> Result<usize, String> {
    // Le fichier de sortie n'est accepté que pour les tests : sinon le pilote demande lui-même.
    if std::env::var("PDFREADER_E2E").is_err() {
        options.output_file = None;
    }
    let progress = Box::new(move |done: usize, total: usize| {
        let _ = app.emit("print-progress", serde_json::json!({ "done": done, "total": total }));
    });
    engine.print(Request::Print { doc, opts: options }, progress).await
}

#[tauri::command]
fn print_cancel(engine: State<'_, Engine>) {
    engine.send(Request::CancelPrint);
}

#[tauri::command]
async fn doc_changed_on_disk(doc: u32, engine: State<'_, Engine>) -> Result<bool, String> {
    engine.ask(Request::ChangedOnDisk { doc }).await
}

#[tauri::command]
async fn doc_reload(doc: u32, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<DocInfo, String> {
    let mut info = engine.reload(doc).await?;
    info.view_state = db.view_state(&info.fingerprint);
    Ok(info)
}

#[tauri::command]
fn recent_star(id: String, starred: bool, db: State<'_, db::Db>) -> Result<(), String> {
    db.set_starred(&id, starred).map_err(|e| e.to_string())
}

#[tauri::command]
async fn doc_count_highlights(doc: u32, page: i32, engine: State<'_, Engine>) -> Result<usize, String> {
    engine.ask(Request::CountHighlights { doc, page }).await
}

#[tauri::command]
async fn doc_save(doc: u32, path: Option<String>, force: Option<bool>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<SaveResult, String> {
    let as_copy = path.is_some();
    let r = engine.save(doc, path.map(PathBuf::from), force.unwrap_or(false)).await?;
    // Enregistrer sur place : même document, nouvelle empreinte. Enregistrer sous : l'original
    // garde la sienne, la copie sera ajoutée aux récents à sa prochaine ouverture.
    if !as_copy {
        let _ = db.rekey(&r.old_fingerprint, &r.fingerprint, r.bytes, None);
    }
    Ok(r)
}

#[tauri::command]
async fn doc_links(doc: u32, page: i32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Links { doc, page }).await
}

#[tauri::command]
async fn doc_bookmarks(doc: u32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Bookmarks { doc }).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn doc_search(
    doc: u32,
    from: i32,
    count: i32,
    query: String,
    match_case: bool,
    whole_word: bool,
    engine: State<'_, Engine>,
) -> Result<Value, String> {
    let count = count.clamp(1, 200);
    engine.ask(Request::Search { doc, from, count, query, match_case, whole_word }).await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewStateIn {
    page: i64,
    zoom_mode: String,
    zoom: Option<f64>,
    layout: String,
    cover: bool,
    rotation: i64,
    panel: Option<String>,
}

#[tauri::command]
fn view_state_set(fingerprint: String, state: ViewStateIn, db: State<'_, db::Db>) -> Result<(), String> {
    let zoom_mode = match state.zoom_mode.as_str() {
        m @ ("fit-page" | "fit-width") => m,
        _ => "custom",
    };
    let layout = match state.layout.as_str() {
        l @ ("single" | "double" | "continuous" | "continuous-double") => l,
        _ => "continuous",
    };
    let rotation = if [0, 90, 180, 270].contains(&state.rotation) { state.rotation } else { 0 };
    let panel = state.panel.as_deref().filter(|p| ["thumbnails", "bookmarks", "comments", "attachments", "signatures", "layers", "articles"].contains(p));
    let zoom = state.zoom.map(|z| z.clamp(0.08, 64.0));
    db.set_view_state(&fingerprint, state.page, zoom_mode, zoom, layout, state.cover, rotation, panel).map_err(|e| e.to_string())
}

#[tauri::command]
async fn doc_set_bookmarks(doc: u32, items: Vec<pdfreader_engine::outline::OutlineItem>, engine: State<'_, Engine>) -> Result<(), String> {
    engine.ask(Request::SetBookmarks { doc, items }).await
}

/// Liens : ajouter, modifier ou supprimer un lien vers une page ou une adresse web.
#[tauri::command]
async fn doc_edit_link(doc: u32, op: pdfreader_engine::links::LinkOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::EditLink { doc, op }).await
}

/// Articles (fils de lecture) : liste, ou remplacement.
#[tauri::command]
async fn doc_articles(doc: u32, list: Option<Vec<pdfreader_engine::articles::Article>>, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Articles { doc, list }).await
}

/// Propriétés du document (titre, auteur…) ou numéros des pages.
#[tauri::command]
async fn doc_edit_document(doc: u32, op: protocol::DocOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::EditDocument { doc, op }).await
}

/// Images d'une page : liste, ajout, placement, rotation, remplacement, suppression.
#[tauri::command]
async fn doc_page_images(doc: u32, page: i32, op: Option<pdfreader_engine::pageimages::ImageOp>, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::PageImages { doc, page, op }).await
}

#[tauri::command]
async fn doc_form_edit(doc: u32, page: i32, op: Option<pdfreader_engine::formedit::FormOp>, select: Option<i32>, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::FormEdit { doc, page, op, select }).await
}

/// Détecter les champs d'une page ou du document, et les créer.
#[tauri::command]
async fn doc_form_detect(
    doc: u32,
    page: Option<i32>,
    bases: std::collections::HashMap<pdfreader_engine::formedit::FieldKind, String>,
    choice: String,
    engine: State<'_, Engine>,
) -> Result<Value, String> {
    engine.ask(Request::FormDetect { doc, page, bases, choice }).await
}

/// Comparer deux documents : le texte d'abord, puis l'aspect, une paire de pages à la fois.
#[tauri::command]
async fn doc_compare(doc: u32, other: u32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Compare { doc, other }).await
}

#[tauri::command]
async fn doc_compare_look(doc: u32, other: u32, old: Option<i32>, new: Option<i32>, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::CompareLook { doc, other, old, new }).await
}

/// Caviarder : supprime réellement ce qui est sous les zones marquées.
#[tauri::command]
async fn doc_redact(doc: u32, areas: Vec<RedactArea>, fill: [u8; 3], engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Redact { doc, areas, fill }).await
}

/// Reconnaître le texte (OCR) : langues, une page, fin de série, retrait.
#[tauri::command]
async fn doc_ocr(doc: u32, op: OcrOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Ocr { doc, op }).await
}

/// Redresser et nettoyer un scan : une page, fin de série, abandon.
#[tauri::command]
async fn doc_scan(doc: u32, op: ScanOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Scan { doc, op }).await
}

/// Calques : liste et affichage (rien n'en va dans le fichier).
#[tauri::command]
async fn doc_layers(doc: u32, op: protocol::LayerOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Layers { doc, op }).await
}

/// Filigrane, en-têtes et pieds de page : réglage en place, application, retrait (annulables).
#[tauri::command]
async fn doc_stamps(doc: u32, op: StampOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Stamps { doc, op }).await
}

/// Texte existant d'une page : lignes, ou modification d'une ligne (annulable avec les pages).
#[tauri::command]
async fn doc_text_edit(doc: u32, page: i32, op: TextEditOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::TextEdit { doc, page, op }).await
}

/// Texte écrit dans le contenu d'une page : liste, ajout ou remplacement, suppression.
#[tauri::command]
async fn doc_page_text(doc: u32, page: i32, op: PageTextOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::PageText { doc, page, op }).await
}

/// Organiser les pages : pivoter, supprimer, déplacer, insérer, annuler, rétablir.
#[tauri::command]
async fn doc_pages(doc: u32, op: PageOp, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.pages(doc, op).await
}

fn pdf_target(path: &str) -> Result<PathBuf, String> {
    if !path.to_ascii_lowercase().ends_with(".pdf") {
        return Err("fichier .pdf attendu".into());
    }
    Ok(PathBuf::from(path))
}

/// Écrit les pages choisies dans un nouveau fichier.
#[tauri::command]
async fn doc_extract_pages(doc: u32, pages: Vec<i32>, path: String, engine: State<'_, Engine>) -> Result<u64, String> {
    engine.ask(Request::ExtractPages { doc, pages, target: pdf_target(&path)? }).await
}

/// Découpe en fichiers de `per_file` pages dans le dossier choisi ; renvoie les fichiers écrits.
#[tauri::command]
async fn doc_split_pages(doc: u32, per_file: i32, folder: String, engine: State<'_, Engine>) -> Result<Vec<String>, String> {
    engine.ask(Request::SplitPages { doc, per_file, folder: PathBuf::from(folder) }).await
}

/// Protège par mot de passe (AES-256) ou retire la protection (`protection` absente), sur place ou
/// dans une copie ; renvoie le document rouvert et le résultat de l'enregistrement.
#[tauri::command]
async fn doc_protect(doc: u32, protection: Option<pdfreader_engine::security::Protection>, path: Option<String>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let target = path.as_deref().map(pdf_target).transpose()?;
    let in_place = target.is_none();
    let v = engine.protect(doc, protection, target).await?;
    if in_place {
        follow_file(&db, &v);
    }
    Ok(v)
}

/// Récents et état de vue suivent le fichier réécrit sur place.
fn follow_file(db: &db::Db, v: &Value) {
    let s = |k: &str| v.pointer(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let bytes = v.pointer("/save/bytes").and_then(Value::as_u64).unwrap_or(0);
    // Protégé : la miniature déjà mémorisée est effacée.
    let encrypted = v.pointer("/info/encrypted").and_then(Value::as_bool).unwrap_or(false);
    let _ = db.rekey(&s("/save/oldFingerprint"), &s("/save/fingerprint"), bytes, encrypted.then_some(&[]));
}

/// Protège par certificat : seules les personnes choisies ouvriront le document.
#[tauri::command]
async fn doc_seal(doc: u32, sealing: pdfreader_engine::pubsec::Sealing, path: Option<String>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let target = path.as_deref().map(pdf_target).transpose()?;
    let in_place = target.is_none();
    let v = engine.seal(doc, sealing, target).await?;
    if in_place {
        follow_file(&db, &v);
    }
    Ok(v)
}

/// Identités numériques de l'utilisateur : liste, vérification d'un fichier .pfx, création.
#[tauri::command]
async fn certificates(op: CertOp, engine: State<'_, Engine>) -> Result<Value, String> {
    if let CertOp::Create { new } = &op
        && new.file.as_ref().is_some_and(|(p, _)| !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pfx") || e.eq_ignore_ascii_case("p12")))
    {
        return Err("fichier .pfx attendu".into());
    }
    if let CertOp::SavePublic { path, .. } = &op
        && !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cer"))
    {
        return Err("fichier .cer attendu".into());
    }
    engine.ask(Request::Certs { op }).await
}

/// Signe avec un certificat, sur place ou dans une copie. `drawn` : ajoute la signature dessinée
/// mémorisée ; `text_image` : texte du cadre en image, si la police standard ne peut pas l'écrire.
#[tauri::command]
async fn doc_sign(doc: u32, req: SignRequest, drawn: bool, text_image: Option<String>, path: Option<String>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let target = path.as_deref().map(pdf_target).transpose()?;
    let in_place = target.is_none();
    let picture = match drawn.then(|| db.signature("signature")).transpose().map_err(|e| e.to_string())?.flatten() {
        Some(s) => decode_png_data_url(&s.data)?,
        None => Vec::new(),
    };
    let text = text_image.as_deref().map(decode_png_data_url).transpose()?.unwrap_or_default();
    let v = engine.sign(doc, req, picture, text, target).await?;
    if in_place {
        let s = |k: &str| v.pointer(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let bytes = v.pointer("/save/bytes").and_then(Value::as_u64).unwrap_or(0);
        let _ = db.rekey(&s("/save/oldFingerprint"), &s("/save/fingerprint"), bytes, None);
    }
    Ok(v)
}

/// Ce qui prend de la place dans le fichier.
#[tauri::command]
async fn doc_audit(doc: u32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Audit { doc }).await
}

/// Compresse le document, sur place ou dans une copie ; renvoie le document rouvert, le résultat de
/// l'enregistrement et les tailles avant / après.
#[tauri::command]
async fn doc_compress(doc: u32, options: pdfreader_engine::compress::CompressOptions, path: Option<String>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let target = path.as_deref().map(pdf_target).transpose()?;
    let in_place = target.is_none();
    let v = engine.compress(doc, options, target).await?;
    if in_place {
        let s = |k: &str| v.pointer(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let bytes = v.pointer("/save/bytes").and_then(Value::as_u64).unwrap_or(0);
        let _ = db.rekey(&s("/save/oldFingerprint"), &s("/save/fingerprint"), bytes, None);
    }
    Ok(v)
}

/// Nettoie le document (informations cachées), sur place ou dans une copie ; renvoie le document
/// rouvert, le résultat de l'enregistrement et ce qui a été retiré.
#[tauri::command]
async fn doc_clean(doc: u32, options: pdfreader_engine::clean::CleanOptions, path: Option<String>, engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let target = path.as_deref().map(pdf_target).transpose()?;
    let in_place = target.is_none();
    let v = engine.clean(doc, options, target).await?;
    if in_place {
        let s = |k: &str| v.pointer(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let bytes = v.pointer("/save/bytes").and_then(Value::as_u64).unwrap_or(0);
        let _ = db.rekey(&s("/save/oldFingerprint"), &s("/save/fingerprint"), bytes, None);
    }
    Ok(v)
}

/// Exporte le texte des pages (toutes si `pages` est vide) dans un fichier texte.
#[tauri::command]
async fn doc_export_text(doc: u32, pages: Vec<i32>, path: String, engine: State<'_, Engine>) -> Result<Value, String> {
    if !path.to_ascii_lowercase().ends_with(".txt") {
        return Err("fichier texte attendu".into());
    }
    engine.ask(Request::ExportText { doc, pages, target: PathBuf::from(path) }).await
}

/// Fichiers Word, Excel et PowerPoint écrits depuis l'ouverture de l'application : les seuls que « Ouvrir » accepte.
#[derive(Default)]
struct OfficeFiles {
    current: Mutex<Option<String>>,
    written: Mutex<std::collections::HashSet<String>>,
}

/// Étape d'un export vers Word, Excel ou PowerPoint ; à la fin, le bilan.
#[tauri::command]
async fn doc_export_office(doc: u32, step: OfficeStep, engine: State<'_, Engine>, files: State<'_, OfficeFiles>) -> Result<Value, String> {
    if let OfficeStep::Start { target, sheets, slides } = &step {
        let (wanted, refused) = match (sheets, slides) {
            (_, Some(_)) => ("pptx", "présentation PowerPoint attendue"),
            (Some(_), _) => ("xlsx", "classeur Excel attendu"),
            _ => ("docx", "fichier Word attendu"),
        };
        if !target.extension().is_some_and(|e| e.eq_ignore_ascii_case(wanted)) {
            return Err(refused.into());
        }
        *files.current.lock().unwrap() = Some(target.display().to_string());
    }
    let last = matches!(step, OfficeStep::Finish);
    let v = engine.ask(Request::ExportOffice { doc, step }).await?;
    if last && let Some(t) = files.current.lock().unwrap().take() {
        files.written.lock().unwrap().insert(t);
    }
    Ok(v)
}

/// Ouvre un fichier Word, Excel ou PowerPoint que l'application vient d'écrire, dans le programme choisi par Windows.
#[tauri::command]
fn open_exported(path: String, files: State<'_, OfficeFiles>) -> Result<(), String> {
    if !files.written.lock().unwrap().contains(&path) {
        return Err("fichier inconnu".into());
    }
    shell_open(&path)
}

/// Exporte une page en image (PNG ou JPEG) ; renvoie le chemin écrit et les dimensions.
#[tauri::command]
async fn doc_export_image(doc: u32, page: i32, options: pdfreader_engine::export::ImageOptions, path: String, unique: bool, engine: State<'_, Engine>) -> Result<Value, String> {
    let lower = path.to_ascii_lowercase();
    if ![".png", ".jpg", ".jpeg"].iter().any(|e| lower.ends_with(e)) {
        return Err("fichier image attendu".into());
    }
    engine.ask(Request::ExportImage { doc, page, options, target: PathBuf::from(path), unique }).await
}

/// Combine des PDF et des images, dans l'ordre, en un nouveau fichier ; renvoie le nombre de pages.
#[tauri::command]
async fn pdf_combine(paths: Vec<String>, path: String, image_page: pdfreader_engine::images::ImagePageOptions, engine: State<'_, Engine>) -> Result<i32, String> {
    let target = pdf_target(&path)?;
    engine.ask(Request::Combine { sources: paths.into_iter().map(PathBuf::from).collect(), target, image_page }).await
}

/// Numérotation Bates d'une série : un fichier lu, ou sa copie numérotée écrite dans `folder`.
#[tauri::command]
async fn pdf_number(path: String, numbering: Option<pdfreader_engine::bates::Bates>, folder: String, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::NumberFile { path: PathBuf::from(path), numbering: numbering.map(|n| (n, PathBuf::from(folder))) }).await
}

/// Recherche dans un dossier : arrête la précédente, liste les PDF, donne le numéro de celle-ci.
#[tauri::command]
async fn folder_search_start(folder: String, deep: bool, app: AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let search = app.state::<folder::FolderSearch>().start();
        let list = folder::list(Path::new(&folder), deep)?;
        Ok(serde_json::json!({ "search": search, "list": list }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Arrête la recherche : ses processus rendent les fichiers et la mémoire.
#[tauri::command]
async fn folder_search_stop(search: u64, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<folder::FolderSearch>().stop(search)).await.map_err(|e| e.to_string())
}

/// Mots cherchés, et comment.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Wanted {
    query: String,
    match_case: bool,
    whole_word: bool,
}

/// Cherche dans quelques pages d'un des fichiers, avec le processus `worker`.
#[tauri::command]
async fn folder_search_file(search: u64, worker: usize, path: String, from: i32, count: i32, wanted: Wanted, app: AppHandle) -> Result<Value, String> {
    if !path.to_ascii_lowercase().ends_with(".pdf") {
        return Err("fichier .pdf attendu".into());
    }
    let Wanted { query, match_case, whole_word } = wanted;
    let req = Request::FindInFile { path: PathBuf::from(path), from, count, query, match_case, whole_word };
    tauri::async_runtime::spawn_blocking(move || app.state::<folder::FolderSearch>().ask(search, worker, req)).await.map_err(|e| e.to_string())?
}

/// Image du presse-papiers montrée dans la boîte de création, gardée jusqu'à la création du PDF.
#[derive(Default)]
struct ClipboardImage(Mutex<Option<Vec<u8>>>);

/// Ce que les tests de bout en bout mettent à la place du presse-papiers (jamais celui de
/// l'utilisateur) : fichiers, texte, chemin d'une image PNG.
#[derive(Default, Clone, serde::Deserialize)]
struct FakeClipboard {
    files: Vec<String>,
    text: Option<String>,
    image: Option<PathBuf>,
}

#[derive(Default)]
struct TestClipboard(Mutex<FakeClipboard>);

#[tauri::command]
fn e2e_clipboard(content: FakeClipboard, test: State<'_, TestClipboard>) -> Result<(), String> {
    if !e2e_enabled() {
        return Err("refusé".into());
    }
    *test.0.lock().unwrap() = content;
    Ok(())
}

/// Contenu du presse-papiers, lu quand l'utilisateur demande d'en faire un PDF. L'image reste ici ;
/// l'interface n'en reçoit qu'un aperçu.
#[tauri::command]
async fn clipboard_read(kept: State<'_, ClipboardImage>, test: State<'_, TestClipboard>) -> Result<Value, String> {
    use base64::Engine as _;
    let (files, text, image) = if e2e_enabled() {
        let f = test.0.lock().unwrap().clone();
        let image = f.image.and_then(|p| std::fs::read(p).ok()).and_then(|b| pdfreader_engine::clipboard::picture(b).ok());
        (f.files, f.text, image)
    } else {
        let c = tauri::async_runtime::spawn_blocking(pdfreader_engine::clipboard::read).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        (c.files.iter().map(|p| p.display().to_string()).collect(), c.text, c.image)
    };
    let shown = image.as_ref().map(|i| {
        let preview = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&i.preview));
        serde_json::json!({ "width": i.width, "height": i.height, "preview": preview })
    });
    *kept.0.lock().unwrap() = image.map(|i| i.png);
    Ok(serde_json::json!({ "files": files, "text": text, "image": shown }))
}

/// La boîte de création est fermée : l'image du presse-papiers n'est plus gardée.
#[tauri::command]
fn clipboard_release(kept: State<'_, ClipboardImage>) {
    *kept.0.lock().unwrap() = None;
}

/// Crée un PDF : pages blanches, texte, ou image du presse-papiers.
#[tauri::command]
async fn pdf_create(content: NewContent, path: String, engine: State<'_, Engine>, kept: State<'_, ClipboardImage>) -> Result<Value, String> {
    let target = pdf_target(&path)?;
    let data = match content {
        NewContent::Image { .. } => kept.0.lock().unwrap().clone().ok_or("image_unreadable: presse-papiers")?,
        _ => Vec::new(),
    };
    engine.call(Request::Create { content, target }, data).await.map(|(v, _)| v).map_err(engine::Fail::message)
}

/// Bords vides autour du contenu d'une page, pour proposer un rognage.
#[tauri::command]
async fn doc_page_edges(doc: u32, page: i32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::PageEdges { doc, page }).await
}

#[tauri::command]
async fn doc_properties(doc: u32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Properties { doc }).await
}

#[tauri::command]
async fn doc_attachments(doc: u32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Attachments { doc }).await
}

async fn attachment_bytes(engine: &Engine, doc: u32, source: AttachmentSource) -> Result<(String, Vec<u8>), String> {
    let (name, bytes) = engine.call(Request::AttachmentBytes { doc, source }, Vec::new()).await.map_err(engine::Fail::message)?;
    Ok((name.as_str().unwrap_or_default().to_string(), bytes))
}

/// Taille d'un fichier qu'on joint à un commentaire, au plus (octets).
const MAX_JOINED: u64 = 100 << 20;

/// Joint un fichier du disque à une page.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn annot_add_file(doc: u32, page: i32, x: f32, y: f32, path: String, color: [u8; 3], engine: State<'_, Engine>, db: State<'_, db::Db>) -> Result<Value, String> {
    let author = comment_author(&db);
    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).ok_or("nom de fichier invalide")?;
    let data = scan::apart(move || {
        let about = std::fs::metadata(&path)?;
        anyhow::ensure!(about.is_file(), "not_file");
        anyhow::ensure!(about.len() <= MAX_JOINED, "too_big");
        Ok(std::fs::read(&path)?)
    })
    .await?;
    let (v, _) = engine.call(Request::Annot { doc, page, op: AnnotOp::File { x, y, name, color, author } }, data).await.map_err(engine::Fail::message)?;
    Ok(v)
}

/// Enregistre une pièce jointe là où l'utilisateur l'a choisi. Jamais exécutée.
#[tauri::command]
async fn attachment_save(doc: u32, source: AttachmentSource, path: String, engine: State<'_, Engine>) -> Result<u64, String> {
    let (_, bytes) = attachment_bytes(&engine, doc, source).await?;
    pdfreader_engine::atomic_write(Path::new(&path), |f| {
        use std::io::Write;
        f.write_all(&bytes)?;
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(bytes.len() as u64)
}

/// Pièce jointe PDF : copiée dans le dossier de données de l'application, pour être ouverte dans
/// PDFReader. Refusé pour tout autre type de fichier.
#[tauri::command]
async fn attachment_open_pdf(doc: u32, source: AttachmentSource, engine: State<'_, Engine>, dir: State<'_, DataDir>) -> Result<String, String> {
    let (name, bytes) = attachment_bytes(&engine, doc, source).await?;
    if !name.to_ascii_lowercase().ends_with(".pdf") || !bytes.starts_with(b"%PDF") {
        return Err("not_pdf".into());
    }
    keep_copy(&dir.0.join("attachments"), &name[..name.len() - 4], &bytes)
}

/// Copie de travail d'un PDF, dans les données de l'application ; réutilisée si elle est identique.
fn keep_copy(folder: &Path, stem: &str, bytes: &[u8]) -> Result<String, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut target = folder.join(format!("{stem}.pdf"));
    let mut n = 2;
    while target.exists() && std::fs::read(&target).map(|b| b != bytes).unwrap_or(true) {
        target = folder.join(format!("{stem} ({n}).pdf"));
        n += 1;
    }
    if !target.exists() {
        std::fs::write(&target, bytes).map_err(|e| e.to_string())?;
    }
    Ok(target.display().to_string())
}

/// Contrôle les signatures numériques d'un document.
#[tauri::command]
async fn doc_signatures(doc: u32, engine: State<'_, Engine>) -> Result<Value, String> {
    engine.ask(Request::Signatures { doc }).await
}

/// Version du document que voyait un signataire (début du fichier jusqu'à `end`), copiée dans les
/// données de l'application sous le nom `stem` pour être ouverte dans PDFReader.
#[tauri::command]
async fn signed_version(doc: u32, end: u64, stem: String, engine: State<'_, Engine>, dir: State<'_, DataDir>) -> Result<String, String> {
    let (_, bytes) = engine.call(Request::SignedVersion { doc, end }, Vec::new()).await.map_err(engine::Fail::message)?;
    let clean: String = stem.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).take(120).collect();
    keep_copy(&dir.0.join("signed"), clean.trim().trim_end_matches('.'), &bytes)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn doc_search_snippets(
    doc: u32,
    from: i32,
    count: i32,
    query: String,
    match_case: bool,
    whole_word: bool,
    already: usize,
    engine: State<'_, Engine>,
) -> Result<Value, String> {
    engine.ask(Request::SearchSnippets { doc, from, count, query, match_case, whole_word, already }).await
}

/// Préférences non exportées : propres à ce poste.
const PREFS_NOT_EXPORTED: [&str; 4] = ["updatesLastCheck", "trustedSigners", "searchFolder", "scanner"];
const PREFS_FILE_MAX: u64 = 1024 * 1024;

fn valid_pref_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// Exporte les préférences dans un fichier JSON (sans les signatures, qui restent sur ce poste).
#[tauri::command]
fn pref_export(path: String, db: State<'_, db::Db>) -> Result<usize, String> {
    if !path.to_ascii_lowercase().ends_with(".json") {
        return Err("fichier .json attendu".into());
    }
    let mut prefs = db.preferences().map_err(|e| e.to_string())?;
    prefs.retain(|k, _| !PREFS_NOT_EXPORTED.contains(&k.as_str()));
    let n = prefs.len();
    let out = serde_json::json!({ "app": "PDFReader", "kind": "preferences", "version": 1, "preferences": prefs });
    std::fs::write(&path, serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(n)
}

/// Importe un fichier exporté par `pref_export` : les clés présentes remplacent les réglages
/// actuels. Fichier refusé s'il n'en vient pas, ou s'il est démesuré.
#[tauri::command]
fn pref_import(path: String, db: State<'_, db::Db>) -> Result<usize, String> {
    let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > PREFS_FILE_MAX {
        return Err("invalid_file".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| "invalid_file".to_string())?;
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "invalid_file".to_string())?;
    if v.get("app").and_then(|a| a.as_str()) != Some("PDFReader") || v.get("kind").and_then(|a| a.as_str()) != Some("preferences") {
        return Err("invalid_file".into());
    }
    let prefs = v.get("preferences").and_then(|p| p.as_object()).ok_or("invalid_file")?;
    let mut n = 0;
    for (k, val) in prefs {
        if !valid_pref_key(k) || PREFS_NOT_EXPORTED.contains(&k.as_str()) || val.to_string().len() > 64 * 1024 {
            continue;
        }
        db.set_preference(k, val).map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(n)
}

#[tauri::command]
fn pref_all(db: State<'_, db::Db>) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    db.preferences().map_err(|e| e.to_string())
}

#[tauri::command]
fn pref_set(key: String, value: serde_json::Value, db: State<'_, db::Db>) -> Result<(), String> {
    if key.is_empty() || key.len() > 64 {
        return Err("clé invalide".into());
    }
    db.set_preference(&key, &value).map_err(|e| e.to_string())
}

/// Ouvre une adresse web dans le navigateur par défaut, après confirmation dans l'interface.
/// Seuls http, https et mailto sont acceptés : jamais de fichier local ni de programme.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")) || url.len() > 4096 {
        return Err("adresse refusée".into());
    }
    if url.chars().any(|c| c.is_control()) {
        return Err("adresse refusée".into());
    }
    shell_open(url.trim())
}

#[cfg(windows)]
fn shell_open(url: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    let r = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    // ShellExecuteW renvoie une valeur > 32 en cas de succès.
    if r.0 as isize > 32 { Ok(()) } else { Err(format!("ouverture impossible ({})", r.0 as isize)) }
}

#[cfg(not(windows))]
fn shell_open(url: &str) -> Result<(), String> {
    std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn doc_close(doc: u32, engine: State<'_, Engine>) {
    engine.send(Request::Close { doc });
}

#[tauri::command]
fn recent_list(db: State<'_, db::Db>) -> Result<Vec<db::RecentFile>, String> {
    db.list(50).map_err(|e| e.to_string())
}

#[tauri::command]
fn recent_remove(id: String, db: State<'_, db::Db>) -> Result<(), String> {
    db.remove(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn author(db: State<'_, db::Db>) -> String {
    comment_author(&db)
}

/// Tests de bout en bout : actifs seulement avec la variable PDFREADER_E2E (jamais en usage normal).
#[tauri::command]
fn e2e_enabled() -> bool {
    std::env::var("PDFREADER_E2E").is_ok()
}

#[tauri::command]
fn e2e_pause() -> u32 {
    if std::env::var("PDFREADER_E2E").is_err() {
        return 0;
    }
    std::env::var("PDFREADER_E2E_PAUSE").ok().and_then(|v| v.parse().ok()).unwrap_or(0).min(10_000)
}

/// Étape demandée au scénario (« crash » : préparer une copie de récupération puis quitter net).
#[tauri::command]
fn e2e_stage() -> String {
    if std::env::var("PDFREADER_E2E").is_err() {
        return String::new();
    }
    std::env::var("PDFREADER_E2E_STAGE").unwrap_or_default()
}

/// Tests de bout en bout seulement : fait planter (« crash ») ou bloquer (« hang ») le moteur
/// pendant une demande sur `doc`, pour vérifier sa relance et la réouverture des documents.
#[tauri::command]
async fn e2e_engine_fault(kind: String, doc: Option<u32>, engine: State<'_, Engine>) -> Result<(), String> {
    if std::env::var("PDFREADER_E2E").is_err() {
        return Err("refusé".into());
    }
    let req = match kind.as_str() {
        "crash" => Request::TestCrash { doc },
        "hang" => Request::TestHang { doc },
        _ => return Err("inconnu".into()),
    };
    let _ = engine.call(req, Vec::new()).await;
    Ok(())
}

#[tauri::command]
fn e2e_report(report: String, app: AppHandle) {
    if let Ok(path) = std::env::var("PDFREADER_E2E") {
        let _ = std::fs::write(path, report);
        app.exit(0);
    }
}

/// Dossier de données (base locale, copies de récupération). Les tests de bout en bout
/// (PDFREADER_E2E) utilisent toujours un dossier à part, à côté de leur rapport : ils ne touchent
/// jamais aux récents, aux préférences ni à la signature de l'utilisateur. PDFREADER_DATA_DIR
/// permet de le choisir (captures d'écran, version portable).
fn data_dir(app: &AppHandle) -> PathBuf {
    if let Ok(d) = std::env::var("PDFREADER_DATA_DIR")
        && !d.trim().is_empty()
    {
        return PathBuf::from(d);
    }
    if let Ok(report) = std::env::var("PDFREADER_E2E") {
        return Path::new(&report).parent().unwrap_or(Path::new(".")).join("e2e-data");
    }
    app.path().app_data_dir().expect("dossier de données")
}

// ------------------------------------------------------------------ PDFium et protocole

fn pdfium_dir(app: &AppHandle) -> PathBuf {
    let mut candidates = Vec::new();
    if let Ok(r) = app.path().resource_dir() {
        candidates.push(r);
    }
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        candidates.push(exe_dir);
    }
    if (cfg!(debug_assertions) || std::env::var("PDFREADER_DEV").is_ok())
        && let Some(root) = repo_root()
    {
        candidates.push(root.join("vendor").join("pdfium-win-x64").join("bin"));
    }
    let first = candidates.first().cloned().unwrap_or_else(|| PathBuf::from("."));
    candidates.into_iter().find(|d| d.join("pdfium.dll").exists()).unwrap_or(first)
}

/// Racine du dépôt, pour le développement. En version publiée, déduite de l'emplacement de
/// l'exécutable (target/release/PDFReader.exe) : aucun chemin de la machine de compilation
/// n'est inscrit dans le binaire.
fn repo_root() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join(".."))
    }
    #[cfg(not(debug_assertions))]
    {
        let exe = std::env::current_exe().ok()?;
        exe.parent()?.parent()?.parent().map(Path::to_path_buf)
    }
}

/// `pdfpage://localhost/tile/<session>/<doc>/<gen>/<ver>/<page>/<scale>/<x>/<y>` (WebP) et `/thumb/<id>`
/// (PNG). `session` (propre à chaque lancement) et `gen` / `ver` ne servent qu'à rendre l'adresse
/// unique : les tuiles sont gardées en cache par la WebView, d'une session à l'autre.
fn handle_protocol(app: &AppHandle, request: tauri::http::Request<Vec<u8>>, responder: tauri::UriSchemeResponder) {
    let path = request.uri().path().trim_start_matches('/').to_string();
    let parts: Vec<&str> = path.split('/').collect();
    let bad = |responder: tauri::UriSchemeResponder| {
        responder.respond(Response::builder().status(400).body(b"requete invalide".to_vec()).unwrap());
    };
    match parts.first().copied() {
        Some("tile") if parts.len() == 9 => {
            let n = |i: usize| parts[i].parse::<f32>().ok();
            let (Some(doc), Some(page), Some(scale), Some(x), Some(y)) = (n(2), n(5), n(6), n(7), n(8)) else {
                return bad(responder);
            };
            if !(0.01..=64.0).contains(&scale) {
                return bad(responder);
            }
            let engine = app.state::<Engine>();
            engine.tile(Request::Tile { doc: doc as u32, page: page as i32, scale, x: x as i32, y: y as i32, size: 512 }, responder);
        }
        Some("thumb") if parts.len() == 2 => {
            let db = app.state::<db::Db>();
            match db.thumbnail(parts[1]) {
                Some(png) => responder.respond(
                    Response::builder().status(200).header("Content-Type", "image/png").header("Cache-Control", "no-cache").body(png).unwrap(),
                ),
                None => responder.respond(Response::builder().status(404).body(Vec::new()).unwrap()),
            }
        }
        _ => bad(responder),
    }
}

/// L'interface s'affiche avec WebView2. L'installateur le met s'il manque, pas le Microsoft Store : sur un Windows 10 qui ne
/// l'a pas, le dire plutôt que se fermer sans un mot.
fn webview_ready() -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString;
    use windows::core::{w, PWSTR};
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION};
    let mut version = PWSTR::null();
    let found = unsafe { GetAvailableCoreWebView2BrowserVersionString(None, &mut version) }.is_ok() && !version.is_null();
    if found {
        unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(version.0 as *const _)) };
    } else {
        unsafe {
            MessageBoxW(
                None,
                w!("Il manque à Windows un composant gratuit de Microsoft, « WebView2 Runtime ». Installez-le depuis le site de Microsoft, puis relancez PDFReader.\n\nWindows is missing a free Microsoft component, the “WebView2 Runtime”. Install it from the Microsoft website, then start PDFReader again.\n\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703"),
                w!("PDFReader"),
                MB_ICONINFORMATION,
            )
        };
    }
    found
}

fn main() {
    // Processus moteur (lancé par l'application elle-même) : pas d'interface.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--engine-host") {
        host::main(PathBuf::from(args.get(2).cloned().unwrap_or_default()));
        return;
    }
    // Page web mise en PDF : voir `webpage.rs`.
    if args.get(1).map(String::as_str) == Some("--web-page") {
        webpage::main();
        return;
    }
    // Imprimante « PDFReader » : voir `printer.rs`.
    match args.get(1).map(String::as_str) {
        Some("--printer-add" | "--printer-remove") => std::process::exit(printer::elevated(&args[1..])),
        Some("--print-watch") => return printer::watch(),
        Some(what @ ("--print-pause" | "--print-resume" | "--print-forget")) => return printer::setup(what),
        _ => {}
    }
    if !webview_ready() {
        return;
    }
    let mut builder = tauri::Builder::default();
    // Tests de bout en bout : plusieurs passages en même temps, chacun avec ses données. En usage
    // normal, une seule fenêtre.
    if !e2e_enabled() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            // Deuxième lancement (double-clic sur un autre PDF) : on l'ouvre dans la fenêtre existante.
            let printed = args.iter().any(|a| a == "--printed");
            let files = pdf_args(args, Path::new(&cwd));
            let _ = app.emit("open-files", files);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                if printed {
                    // Réveillée par une impression, la fenêtre n'a pas le droit de passer devant : ce détour l'y amène.
                    let _ = w.set_always_on_top(true).and_then(|()| w.set_always_on_top(false));
                    let _ = app.emit("printed", ());
                }
                let _ = w.set_focus();
            }
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            let engine = Engine::start(pdfium_dir(&handle));
            engine.attach(handle.clone());
            app.manage(engine);
            let dir = data_dir(&handle);
            let db = db::Db::open(&dir).expect("base locale");
            // Ménage : fichiers de récupération que plus aucune ligne ne référence.
            if let (Ok(known), Ok(files)) = (db.snapshots(), std::fs::read_dir(dir.join("recovery"))) {
                for f in files.flatten() {
                    let p = f.path().display().to_string();
                    if !known.iter().any(|k| k.2 == p) {
                        let _ = std::fs::remove_file(f.path());
                    }
                }
            }
            app.manage(db);
            app.manage(scan::ScanDesk::new(dir.join("numerisation")));
            app.manage(office::OfficeDesk::new(dir.join("conversion")));
            app.manage(webpage::WebDesk::new(dir.join("page-web")));
            app.manage(DataDir(dir));
            if !e2e_enabled() {
                std::thread::spawn(printer::wake);
            }
            app.manage(PendingUpdate::default());
            app.manage(OfficeFiles::default());
            app.manage(ClipboardImage::default());
            app.manage(folder::FolderSearch::new(pdfium_dir(&handle)));
            app.manage(TestClipboard::default());
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("pdfpage", |ctx, request, responder| {
            handle_protocol(ctx.app_handle(), request, responder);
        })
        .invoke_handler(tauri::generate_handler![
            get_launch_files,
            doc_open,
            doc_text_layer,
            doc_reading,
            doc_annotations,
            annot_add_markup,
            annot_add_note,
            annot_add_ink,
            annot_add_shape,
            annot_add_stamp,
            annot_add_custom_stamp,
            stamp_list,
            stamp_save,
            stamp_delete,
            annot_reply,
            annot_set_status,
            annot_react,
            comments_read,
            comments_set_read,
            annot_update,
            annot_delete,
            recent_star,
            printers,
            printer_sheet,
            open_settings,
            legal_document,
            update_check,
            update_install,
            app_info,
            pref_reset,
            recovery_snapshot,
            recovery_clear,
            recovery_list,
            recovery_restore,
            recovery_discard,
            e2e_stage,
            doc_print,
            print_cancel,
            doc_changed_on_disk,
            doc_reload,
            doc_fields,
            field_set,
            fill_add_text,
            fill_add_mark,
            fill_add_textbox,
            fill_add_signature,
            signature_get,
            signature_set,
            signature_delete,
            doc_count_highlights,
            doc_save,
            doc_links,
            doc_bookmarks,
            doc_properties,
            doc_page_edges,
            doc_pages,
            doc_page_text,
            doc_stamps,
            doc_ocr,
            doc_scan,
            doc_layers,
            doc_redact,
            doc_edit_link,
            doc_articles,
            doc_edit_document,
            doc_page_images,
            doc_form_edit,
            doc_form_detect,
            doc_compare,
            doc_compare_look,
            doc_clean,
            doc_export_text,
            doc_export_office,
            open_exported,
            doc_text_edit,
            doc_extract_pages,
            doc_split_pages,
            pdf_combine,
            pdf_number,
            pdf_create,
            folder_search_start,
            folder_search_file,
            folder_search_stop,
            clipboard_read,
            clipboard_release,
            e2e_clipboard,
            doc_export_image,
            doc_protect,
            doc_seal,
            doc_sign,
            certificates,
            doc_signatures,
            signed_version,
            doc_audit,
            doc_compress,
            doc_set_bookmarks,
            doc_attachments,
            annot_add_file,
            attachment_save,
            scan::scanner_list,
            scan::scanner_sources,
            scan::scan_run,
            scan::scan_cancel,
            scan::scan_create,
            scan::scan_release,
            office::office_source,
            office::office_create,
            office::office_cancel,
            webpage::web_create,
            webpage::web_cancel,
            webpage::e2e_site,
            printer::printer_state,
            printer::printer_set,
            printer::printed_list,
            printer::printed_save,
            printer::printed_drop,
            printer::e2e_print,
            spelling::spell_languages,
            spelling::spell_check,
            spelling::spell_suggest,
            spelling::spell_learn,
            attachment_open_pdf,
            doc_search_snippets,
            pref_export,
            pref_import,
            doc_search,
            view_state_set,
            pref_all,
            pref_set,
            open_url,
            doc_close,
            recent_list,
            recent_remove,
            author,
            e2e_enabled,
            e2e_pause,
            e2e_report,
            e2e_engine_fault
        ])
        .run(tauri::generate_context!())
        .expect("erreur au lancement de PDFReader");
}
