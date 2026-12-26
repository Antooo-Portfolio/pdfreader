//! Numérisation : pages prises sur le scanner, gardées dans un dossier de travail jusqu'à la création
//! du PDF. Elle se fait ici et non dans le moteur, qui continue de servir les documents ouverts.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};
use base64::Engine as _;
use pdfreader_engine::scanner::{self, Job, Page, Scanner, Source};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::protocol::Created;

/// Pages numérisées, en attente du PDF. Le dossier est vidé à la fermeture de la boîte, et au
/// démarrage si l'application s'était arrêtée avant.
pub struct ScanDesk {
    folder: PathBuf,
    /// Une numérisation à la fois.
    pages: Mutex<Vec<Page>>,
    stop: AtomicBool,
}

impl ScanDesk {
    pub fn new(folder: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&folder);
        ScanDesk { folder, pages: Mutex::default(), stop: AtomicBool::new(false) }
    }
}

#[derive(Serialize)]
pub struct Shown {
    /// Rang de la page dans la numérisation, qui la désigne ensuite.
    id: usize,
    width: u32,
    height: u32,
    dpi: [f32; 2],
    preview: String,
}

/// Pages ajoutées ; `error` : la numérisation s'est arrêtée en route.
#[derive(Serialize)]
pub struct Added {
    pages: Vec<Shown>,
    error: Option<String>,
}

#[derive(Deserialize)]
pub struct Chosen {
    id: usize,
    /// Quarts de tour, sens des aiguilles d'une montre.
    turns: i32,
}

/// Fait un travail long hors du fil de l'interface.
pub async fn apart<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn scanner_list() -> Result<Vec<Scanner>, String> {
    apart(|| if crate::e2e_enabled() { Ok(scanner::fake::list()) } else { scanner::list() }).await
}

#[tauri::command]
pub async fn scanner_sources(id: String) -> Result<Vec<Source>, String> {
    apart(move || if crate::e2e_enabled() { scanner::fake::sources(&id) } else { scanner::sources(&id) }).await
}

/// Numérise et ajoute les pages prises.
#[tauri::command]
pub async fn scan_run(job: Job, app: AppHandle) -> Result<Added, String> {
    app.state::<ScanDesk>().stop.store(false, Ordering::Relaxed);
    apart(move || run(&job, &app)).await
}

fn run(job: &Job, app: &AppHandle) -> Result<Added> {
    let desk = app.state::<ScanDesk>();
    let Ok(mut pages) = desk.pages.try_lock() else { bail!("scanner_busy") };
    let raw = desk.folder.join("brut");
    let _ = std::fs::remove_dir_all(&raw);
    std::fs::create_dir_all(&raw)?;
    let progress = |n: u32| {
        let _ = app.emit("scan-progress", n);
    };
    let taken = if crate::e2e_enabled() { scanner::fake::scan(job, &raw, &progress, &desk.stop) } else { scanner::scan(job, &raw, &progress, &desk.stop) };
    let mut added = Added { pages: Vec::new(), error: None };
    let result = taken.map(|taken| {
        added.error = taken.error;
        for file in &taken.files {
            let id = pages.len();
            match scanner::keep(file, &desk.folder, id as u32, job.tint, taken.dpi) {
                Ok((page, preview)) => {
                    let preview = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(preview));
                    added.pages.push(Shown { id, width: page.width, height: page.height, dpi: page.dpi, preview });
                    pages.push(page);
                }
                // Page coupée par l'arrêt : le motif est déjà connu.
                Err(e) => added.error = added.error.take().or_else(|| Some(e.to_string())),
            }
        }
    });
    let _ = std::fs::remove_dir_all(&raw);
    result?;
    if added.pages.is_empty() {
        bail!(added.error.unwrap_or_else(|| "no_paper".into()));
    }
    Ok(added)
}

#[tauri::command]
pub fn scan_cancel(desk: State<'_, ScanDesk>) {
    desk.stop.store(true, Ordering::Relaxed);
}

/// Écrit le PDF des pages choisies, dans l'ordre donné.
#[tauri::command]
pub async fn scan_create(pages: Vec<Chosen>, path: String, app: AppHandle) -> Result<Created, String> {
    let target = crate::pdf_target(&path)?;
    let made = apart(move || {
        let desk = app.state::<ScanDesk>();
        let Ok(kept) = desk.pages.try_lock() else { bail!("scanner_busy") };
        let chosen: Vec<(Page, i32)> = pages.iter().filter_map(|c| Some((kept.get(c.id)?.clone(), c.turns))).collect();
        if chosen.len() != pages.len() {
            bail!("page inconnue");
        }
        pdfreader_engine::atomic_write(&target, |f| scanner::pdf(&chosen, &mut std::io::BufWriter::new(f)))?;
        Ok(Created { pages: chosen.len(), missing: 0 })
    });
    made.await.map_err(locked_target)
}

/// Accès refusé : le fichier à remplacer est ouvert ailleurs.
pub fn locked_target(m: String) -> String {
    if !m.starts_with("office_") && (m.contains("os error 32") || m.contains("os error 5")) { "file_locked".into() } else { m }
}

/// La boîte est fermée : les pages numérisées ne sont plus gardées.
#[tauri::command]
pub async fn scan_release(app: AppHandle) -> Result<(), String> {
    app.state::<ScanDesk>().stop.store(true, Ordering::Relaxed);
    apart(move || {
        let desk = app.state::<ScanDesk>();
        let mut pages = desk.pages.lock().unwrap_or_else(|e| e.into_inner());
        pages.clear();
        let _ = std::fs::remove_dir_all(&desk.folder);
        Ok(())
    })
    .await
}
