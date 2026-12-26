//! Créer un PDF depuis Word, Excel ou PowerPoint, avec le logiciel installé sur l'ordinateur. Comme la
//! numérisation, hors du moteur, qui continue de servir les documents ouverts.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};
use pdfreader_engine::office::{self, How, Kind, Tool};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::protocol::Created;

pub struct OfficeDesk {
    folder: PathBuf,
    /// Une conversion à la fois.
    busy: Mutex<()>,
    stop: AtomicBool,
}

impl OfficeDesk {
    pub fn new(folder: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&folder);
        OfficeDesk { folder, busy: Mutex::default(), stop: AtomicBool::new(false) }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    kind: Kind,
    /// Logiciels capables de le convertir, le plus fidèle d'abord.
    tools: Vec<Tool>,
    from_internet: bool,
}

#[tauri::command]
pub async fn office_source(path: String) -> Result<Source, String> {
    let path = Path::new(&path);
    let kind = office::kind(path).ok_or("office_kind")?;
    let tools = if crate::e2e_enabled() { office::fake::tools(kind) } else { office::tools(kind) };
    Ok(Source { kind, tools, from_internet: pdfreader_engine::navigation::from_internet(path) })
}

#[tauri::command]
pub async fn office_create(source: String, path: String, how: How, app: AppHandle) -> Result<Created, String> {
    let target = crate::pdf_target(&path)?;
    app.state::<OfficeDesk>().stop.store(false, Ordering::Relaxed);
    let made = crate::scan::apart(move || {
        let desk = app.state::<OfficeDesk>();
        let Ok(_one) = desk.busy.try_lock() else { bail!("office_busy") };
        let source = Path::new(&source);
        let pages = if crate::e2e_enabled() { office::fake::convert(source, &target, how, &desk.stop) } else { office::convert(source, &target, &desk.folder, how, &desk.stop) }?;
        Ok(Created { pages, missing: 0 })
    });
    made.await.map_err(crate::scan::locked_target)
}

#[tauri::command]
pub fn office_cancel(desk: State<'_, OfficeDesk>) {
    desk.stop.store(true, Ordering::Relaxed);
}
