//! Créer un PDF depuis Word, Excel ou PowerPoint, avec le logiciel déjà installé sur l'ordinateur :
//! Microsoft Office (automatisation COM) ou LibreOffice (ligne de commande). Rien n'est envoyé.
//!
//! - L'original n'est jamais ouvert : une copie de travail l'est, en lecture seule, macros interdites.
//! - Un Word, Excel ou PowerPoint que l'utilisateur emploie n'est jamais fermé ni arrêté.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CLSIDFromProgID, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
    DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO, IDispatch,
};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY, RegGetValueW};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
use windows::core::{BOOL, GUID, HRESULT, HSTRING, PCWSTR};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Word,
    Excel,
    PowerPoint,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    /// Word, Excel ou PowerPoint, selon le fichier.
    Office,
    LibreOffice,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct How {
    pub tool: Tool,
    /// Excel : chaque feuille réduite à la largeur d'une page.
    pub one_page_wide: bool,
}

/// Genre d'un fichier, d'après son extension.
pub fn kind(path: &Path) -> Option<Kind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "doc" | "docx" | "docm" | "rtf" | "odt" => Some(Kind::Word),
        "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" => Some(Kind::Excel),
        "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "odp" => Some(Kind::PowerPoint),
        _ => None,
    }
}

impl Kind {
    fn prog_id(self) -> &'static str {
        match self {
            Kind::Word => "Word.Application",
            Kind::Excel => "Excel.Application",
            Kind::PowerPoint => "PowerPoint.Application",
        }
    }
    fn program(self) -> &'static str {
        match self {
            Kind::Word => "winword.exe",
            Kind::Excel => "excel.exe",
            Kind::PowerPoint => "powerpnt.exe",
        }
    }
    /// Collection des documents ouverts.
    fn open_files(self) -> &'static str {
        match self {
            Kind::Word => "Documents",
            Kind::Excel => "Workbooks",
            Kind::PowerPoint => "Presentations",
        }
    }
}

/// Logiciels de cet ordinateur capables de convertir ce genre de fichier, le plus fidèle d'abord.
pub fn tools(kind: Kind) -> Vec<Tool> {
    let mut found = Vec::new();
    if class_of(kind).is_ok() {
        found.push(Tool::Office);
    }
    if libreoffice().is_some() {
        found.push(Tool::LibreOffice);
    }
    found
}

fn class_of(kind: Kind) -> windows::core::Result<GUID> {
    // SAFETY : lecture du registre par une chaîne terminée par un zéro.
    unsafe { CLSIDFromProgID(&HSTRING::from(kind.prog_id())) }
}

fn libreoffice() -> Option<PathBuf> {
    [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY]
        .into_iter()
        .filter_map(|view| registry(r"SOFTWARE\LibreOffice\UNO\InstallPath", view))
        .map(|folder| Path::new(&folder).join("soffice.exe"))
        .find(|p| p.is_file())
}

/// Valeur par défaut d'une clé de HKEY_LOCAL_MACHINE.
fn registry(key: &str, view: REG_ROUTINE_FLAGS) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY : le tampon et sa taille en octets vont ensemble ; la valeur rendue est terminée par un zéro.
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(key), PCWSTR::null(), RRF_RT_REG_SZ | view, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }.ok().ok()?;
    let len = buf.iter().position(|c| *c == 0)?;
    String::from_utf16(&buf[..len]).ok()
}

/// Document chiffré, repéré avant d'ouvrir : PowerPoint demanderait le mot de passe dans une fenêtre.
/// Fichier moderne : son enveloppe est alors celle des anciens. Ancien PowerPoint : marque dans
/// l'enregistrement « CurrentUserAtom » (longueur 20, puis jeton des fichiers chiffrés).
fn locked(path: &Path) -> bool {
    const OLD: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    const TOKEN: [u8; 8] = [0x14, 0, 0, 0, 0xDF, 0xC4, 0xD1, 0xF3];
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let mut head = [0u8; 8];
    let old = std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && head == OLD;
    old && match ext.as_str() {
        "ppt" | "pps" => std::fs::read(path).is_ok_and(|b| b.windows(8).any(|w| w == TOKEN)),
        e => e.len() == 4,
    }
}

/// Dossier de travail d'une conversion, effacé quand elle est finie.
struct Desk(PathBuf);

impl Drop for Desk {
    fn drop(&mut self) {
        // Le logiciel met parfois un instant à lâcher la copie.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

/// Ce que la conversion fait savoir pendant qu'elle travaille.
#[derive(Default)]
struct Shared {
    /// Processus lancé pour nous (0 : aucun, ou celui de l'utilisateur).
    process: AtomicU32,
    done: AtomicBool,
}

/// Convertit `source` et écrit le PDF dans `target`. `base` : dossier de travail. Rend le nombre de pages.
/// Erreurs : « office_kind », « office_password », « office_read », « office_start », « office_open »,
/// « office_export », « cancelled » ; après deux-points, le détail donné par le logiciel.
pub fn convert(source: &Path, target: &Path, base: &Path, how: How, stop: &AtomicBool) -> Result<usize> {
    let kind = kind(source).ok_or_else(|| anyhow!("office_kind"))?;
    if locked(source) {
        bail!("office_password");
    }
    static RUN: AtomicU32 = AtomicU32::new(0);
    let desk = Desk(base.join(format!("{}-{}", std::process::id(), RUN.fetch_add(1, Ordering::Relaxed))));
    std::fs::create_dir_all(desk.0.join("pdf"))?;
    // Même nom que l'original : il figure souvent dans les en-têtes et pieds de page.
    let copy = desk.0.join(source.file_name().context("office_read")?);
    std::fs::copy(source, &copy).map_err(|e| anyhow!("office_read : {e}"))?;
    if let Ok(meta) = std::fs::metadata(&copy) {
        // Un original en lecture seule donnerait une copie impossible à effacer.
        let mut rights = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        let _ = std::fs::set_permissions(&copy, rights);
    }

    let shared = Arc::new(Shared::default());
    let (tell, told) = mpsc::channel();
    let worker = shared.clone();
    std::thread::spawn(move || {
        let (made, closing) = match how.tool {
            Tool::Office => with_office(kind, &copy, &desk.0.join("pdf").join("document.pdf"), how, &worker),
            Tool::LibreOffice => (with_libreoffice(&copy, &desk.0, &worker), None),
        };
        worker.done.store(true, Ordering::Release);
        // Conversion abandonnée : plus personne n'écoute, le dossier est effacé ici.
        let _ = tell.send(made.map(|pdf| (pdf, desk)));
        // Excel met plusieurs secondes à se fermer : personne ne l'attend, mais il n'est pas coupé.
        if let Some(job) = closing {
            job.wait(Duration::from_secs(60));
            job.let_live();
        }
    });
    let (pdf, _desk) = loop {
        match told.recv_timeout(Duration::from_millis(100)) {
            Ok(made) => break made?,
            Err(mpsc::RecvTimeoutError::Timeout) if stop.load(Ordering::Relaxed) => {
                std::thread::spawn(move || give_up(&shared));
                bail!("cancelled");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("office_export"),
        }
    };
    let bytes = std::fs::read(&pdf).map_err(|_| anyhow!("office_export"))?;
    let pages = lopdf::Document::load_mem(&bytes).map(|d| d.get_pages().len()).unwrap_or(0);
    if pages == 0 {
        bail!("office_export");
    }
    crate::atomic_write(target, |f| Ok(std::io::Write::write_all(f, &bytes)?))?;
    Ok(pages)
}

/// Après un abandon : le logiciel a quelques secondes pour finir de lui-même. Ensuite il est arrêté,
/// mais seulement s'il a été lancé pour nous et ne montre aucune fenêtre.
fn give_up(shared: &Shared) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        if shared.done.load(Ordering::Acquire) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let id = shared.process.load(Ordering::Relaxed);
    if id != 0 && !has_window(id) {
        // SAFETY : descripteur ouvert ici et refermé aussitôt.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, id) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Le processus montre-t-il une fenêtre ?
fn has_window(process: u32) -> bool {
    struct Search {
        process: u32,
        found: bool,
    }
    unsafe extern "system" fn look(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY : `data` est l'adresse de `search`, vivante pendant tout le parcours.
        unsafe {
            let search = &mut *(data.0 as *mut Search);
            let mut id = 0;
            GetWindowThreadProcessId(window, Some(&mut id));
            search.found |= id == search.process && IsWindowVisible(window).as_bool();
        }
        BOOL(1)
    }
    let mut search = Search { process, found: false };
    // SAFETY : `look` ne s'exécute que pendant l'appel.
    unsafe {
        let _ = EnumWindows(Some(look), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

/// Processus portant ce nom.
fn running(program: &str) -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY : photo des processus lue avec une structure à la taille annoncée, puis refermée.
    unsafe {
        let Ok(shot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(shot, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(program) {
                found.push(e.th32ProcessID);
            }
            more = Process32NextW(shot, &mut e).is_ok();
        }
        let _ = CloseHandle(shot);
    }
    found
}

// ------------------------------------------------------------------ Microsoft Office

/// Objet d'Office, commandé par les noms de ses membres.
struct Object(IDispatch);

/// Argument laissé à sa valeur par défaut (VT_ERROR, « paramètre absent »).
fn missing() -> VARIANT {
    let mut v = VARIANT::default();
    // SAFETY : la variante est vide ; le type et le membre de l'union sont posés ensemble.
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = windows::Win32::System::Variant::VT_ERROR;
        inner.Anonymous.scode = 0x8002_0004u32 as i32;
    }
    v
}

fn text(s: &Path) -> VARIANT {
    VARIANT::from(s.to_string_lossy().as_ref())
}

impl Object {
    fn invoke(&self, name: &str, how: DISPATCH_FLAGS, args: &[VARIANT]) -> Result<VARIANT> {
        const NO_ID: GUID = GUID::zeroed();
        const FRENCH: u32 = 0x0400;
        const PROPERTY: i32 = -3;
        const EXCEPTION: HRESULT = HRESULT(0x8002_0009u32 as i32);
        /// Office occupé : l'appel est à refaire.
        const BUSY: [HRESULT; 2] = [HRESULT(0x8001_0001u32 as i32), HRESULT(0x8001_010Au32 as i32)];
        // Dernier argument d'abord.
        let mut args: Vec<VARIANT> = args.iter().rev().cloned().collect();
        let mut property = PROPERTY;
        let put = how == DISPATCH_PROPERTYPUT;
        let params = DISPPARAMS { rgvarg: args.as_mut_ptr(), rgdispidNamedArgs: if put { &mut property } else { std::ptr::null_mut() }, cArgs: args.len() as u32, cNamedArgs: put as u32 };
        let wide = HSTRING::from(name);
        let start = Instant::now();
        loop {
            let (mut id, mut value, mut error) = (0, VARIANT::default(), EXCEPINFO::default());
            // SAFETY : les tableaux d'arguments vivent pendant l'appel ; les sorties sont initialisées.
            let done = unsafe {
                self.0
                    .GetIDsOfNames(&NO_ID, &PCWSTR(wide.as_ptr()), 1, FRENCH, &mut id)
                    .and_then(|_| self.0.Invoke(id, &NO_ID, FRENCH, how, &params, Some(&mut value), Some(&mut error), None))
            };
            match done {
                Ok(()) => return Ok(value),
                Err(e) if BUSY.contains(&e.code()) && start.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(250)),
                Err(e) if e.code() == EXCEPTION && !error.bstrDescription.is_empty() => {
                    // La suite de l'explication donne le chemin de la copie, sans intérêt.
                    bail!("{}", error.bstrDescription.to_string().split(['\r', '\n']).next().unwrap_or_default().trim())
                },
                Err(e) => bail!("{name} : {e}"),
            }
        }
    }
    fn call(&self, name: &str, args: &[VARIANT]) -> Result<VARIANT> {
        self.invoke(name, DISPATCH_METHOD, args)
    }
    fn get(&self, name: &str) -> Result<VARIANT> {
        self.invoke(name, DISPATCH_PROPERTYGET, &[])
    }
    fn set(&self, name: &str, value: VARIANT) -> Result<()> {
        self.invoke(name, DISPATCH_PROPERTYPUT, &[value]).map(|_| ())
    }
    fn of(value: &VARIANT) -> Result<Object> {
        Ok(Object(IDispatch::try_from(value)?))
    }
    fn member(&self, name: &str) -> Result<Object> {
        Object::of(&self.get(name)?)
    }
    fn count(&self) -> Result<i32> {
        Ok(i32::try_from(&self.get("Count")?)?)
    }
}

/// Réglages changés le temps de la conversion, dans Office.
const QUIET: [&str; 2] = ["AutomationSecurity", "DisplayAlerts"];

/// Word, Excel ou PowerPoint, lancé pour nous ou déjà ouvert (PowerPoint n'a qu'un exemplaire).
struct Session {
    app: Object,
    kind: Kind,
    ours: bool,
    before: Vec<(&'static str, VARIANT)>,
    /// PDFReader disparaît pendant la conversion : le logiciel lancé pour lui, invisible, aussi.
    job: Option<Job>,
}

impl Session {
    fn start(kind: Kind, shared: &Shared) -> Result<Session> {
        let class = class_of(kind)?;
        let already = running(kind.program());
        // SAFETY : COM est initialisé sur ce fil.
        let app: IDispatch = unsafe { CoCreateInstance(&class, None, CLSCTX_LOCAL_SERVER)? };
        let new: Vec<u32> = running(kind.program()).into_iter().filter(|p| !already.contains(p)).collect();
        let mut job = None;
        if let [one] = new[..] {
            shared.process.store(one, Ordering::Relaxed);
            job = Job::around(one).ok();
        }
        let app = Object(app);
        let before = QUIET.iter().filter_map(|n| Some((*n, app.get(n).ok()?))).collect();
        let session = Session { app, kind, ours: !new.is_empty(), before, job };
        // 3 : macros interdites, sans question. Si Office refuse, on n'ouvre rien.
        let alerts = if kind == Kind::Excel { VARIANT::from(false) } else { VARIANT::from((kind == Kind::PowerPoint) as i32) };
        match session.app.set("AutomationSecurity", VARIANT::from(3)).and_then(|_| session.app.set("DisplayAlerts", alerts)) {
            Ok(()) => Ok(session),
            Err(e) => {
                session.end();
                Err(e)
            }
        }
    }

    /// Ferme le logiciel lancé pour nous, ou rend le sien à l'utilisateur tel qu'il était.
    /// Rend de quoi attendre la fin du logiciel fermé.
    fn end(self) -> Option<Job> {
        let Session { app, kind, ours, before, job } = self;
        // L'utilisateur a pu ouvrir un document dans cet exemplaire : il reste alors ouvert.
        let empty = app.member(kind.open_files()).and_then(|l| l.count()).is_ok_and(|n| n == 0);
        if ours && empty {
            let _ = app.call("Quit", &[]);
            return job;
        }
        if let Some(job) = &job {
            job.let_live();
        }
        for (name, value) in before {
            let _ = app.set(name, value);
        }
        if ours {
            let _ = app.set("Visible", if kind == Kind::PowerPoint { VARIANT::from(-1) } else { VARIANT::from(true) });
        }
        None
    }
}

fn with_office(kind: Kind, source: &Path, pdf: &Path, how: How, shared: &Shared) -> (Result<PathBuf>, Option<Job>) {
    // SAFETY : fil neuf, sans COM ; tous ses objets sont lâchés avant `CoUninitialize`.
    if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() } {
        return (Err(anyhow!("office_start : {e}")), None);
    }
    let (made, job) = match Session::start(kind, shared) {
        Ok(session) => {
            let made = through(&session, kind, source, pdf, how);
            (made, session.end())
        }
        Err(e) => (Err(anyhow!("office_start : {e}")), None),
    };
    unsafe { CoUninitialize() };
    (made.map(|_| pdf.to_owned()), job)
}

/// Ouvre, exporte et referme le document.
fn through(session: &Session, kind: Kind, source: &Path, pdf: &Path, how: How) -> Result<()> {
    let file = open(session, source).map_err(|e| anyhow!("office_open : {e}"))?;
    let made = export(kind, &file, pdf, how).map_err(|e| anyhow!("office_export : {e}"));
    // Fermé sans rien enregistrer.
    let _ = match kind {
        Kind::Word => file.call("Close", &[VARIANT::from(0)]),
        Kind::Excel => file.call("Close", &[VARIANT::from(false)]),
        Kind::PowerPoint => file.set("Saved", VARIANT::from(-1)).and_then(|_| file.call("Close", &[])),
    };
    made
}

/// Ouvre en lecture seule, sans question ni trace dans les fichiers récents. Le mot de passe donné est
/// faux exprès : un fichier protégé est refusé au lieu d'afficher une demande ; les autres l'ignorent.
fn open(session: &Session, source: &Path) -> Result<Object> {
    let list = session.app.member(session.kind.open_files())?;
    let (yes, no, wrong) = (|| VARIANT::from(true), || VARIANT::from(false), || VARIANT::from("\u{1}"));
    let args = match session.kind {
        // Conversion confirmée, lecture seule, récents, mots de passe, …, invisible, …, encodage demandé.
        Kind::Word => vec![text(source), no(), yes(), no(), wrong(), wrong(), no(), wrong(), wrong(), missing(), missing(), no(), missing(), missing(), yes()],
        // Liens non mis à jour, lecture seule, …, pas ajouté aux récents.
        Kind::Excel => vec![text(source), VARIANT::from(0), yes(), missing(), wrong(), wrong(), yes(), missing(), missing(), no(), no(), missing(), no()],
        // Lecture seule, avec son titre, sans fenêtre.
        Kind::PowerPoint => vec![text(source), VARIANT::from(-1), VARIANT::from(0), VARIANT::from(0)],
    };
    Object::of(&list.call("Open", &args)?)
}

fn export(kind: Kind, file: &Object, pdf: &Path, how: How) -> Result<()> {
    let (yes, no, n) = (|| VARIANT::from(true), || VARIANT::from(false), |v: i32| VARIANT::from(v));
    match kind {
        // Qualité d'impression, tout le document, sans marques de révision, propriétés, signets des
        // titres, structure pour les lecteurs d'écran.
        Kind::Word => file.call("ExportAsFixedFormat", &[text(pdf), n(17), no(), n(0), n(0), n(1), n(1), n(0), yes(), yes(), n(1), yes(), yes(), no()])?,
        Kind::Excel => {
            if how.one_page_wide {
                let sheets = file.member("Worksheets")?;
                for i in 1..=sheets.count()? {
                    let page = Object::of(&sheets.invoke("Item", DISPATCH_PROPERTYGET, &[n(i)])?)?.member("PageSetup")?;
                    page.set("Zoom", no())?;
                    page.set("FitToPagesWide", n(1))?;
                    page.set("FitToPagesTall", no())?;
                }
            }
            file.call("ExportAsFixedFormat", &[n(0), text(pdf), n(0), yes(), no(), missing(), missing(), no()])?
        }
        // 32 : PDF.
        Kind::PowerPoint => file.call("SaveCopyAs", &[text(pdf), n(32)])?,
    };
    Ok(())
}

// ------------------------------------------------------------------ LibreOffice

/// Adresse file:// d'un dossier, accents et espaces codés.
fn url(path: &Path) -> String {
    let mut out = String::from("file:///");
    for b in path.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/").bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Un programme et ceux qu'il lance : tous s'arrêtent avec nous, sauf `let_live`.
struct Job {
    group: HANDLE,
    process: HANDLE,
}

impl Job {
    fn around(process: u32) -> Result<Job> {
        // SAFETY : descripteurs valides, refermés par `drop`.
        unsafe {
            let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, process)?;
            let job = Job { group: CreateJobObjectW(None, PCWSTR::null()).unwrap_or_default(), process };
            job.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
            AssignProcessToJobObject(job.group, job.process)?;
            Ok(job)
        }
    }

    fn limit(&self, flags: JOB_OBJECT_LIMIT) -> Result<()> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = flags;
        // SAFETY : la structure est à la taille annoncée.
        Ok(unsafe { SetInformationJobObject(self.group, JobObjectExtendedLimitInformation, (&raw const info).cast(), std::mem::size_of_val(&info) as u32) }?)
    }

    /// Les programmes continuent sans nous.
    fn let_live(&self) {
        let _ = self.limit(JOB_OBJECT_LIMIT(0));
    }

    /// Attend la fin du programme, au plus `time`.
    fn wait(&self, time: Duration) {
        // SAFETY : descripteur ouvert avec le droit d'attendre.
        unsafe { WaitForSingleObject(self.process, time.as_millis() as u32) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY : descripteurs ouverts par `around`.
        unsafe {
            let _ = CloseHandle(self.process);
            let _ = CloseHandle(self.group);
        }
    }
}

/// LibreOffice, avec un profil à part : les réglages de l'utilisateur ne changent pas, et une fenêtre
/// déjà ouverte n'est pas employée. Ses réglages d'origine n'exécutent pas les macros des documents.
fn with_libreoffice(source: &Path, folder: &Path, shared: &Shared) -> Result<PathBuf> {
    let program = libreoffice().ok_or_else(|| anyhow!("office_start"))?;
    let out = folder.join("pdf");
    let mut child = std::process::Command::new(program)
        .arg(format!("-env:UserInstallation={}", url(&folder.join("profil"))))
        .args(["--headless", "--norestore", "--nolockcheck", "--convert-to", "pdf", "--outdir"])
        .arg(&out)
        .arg(source)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("office_start : {e}"))?;
    let _job = Job::around(child.id()).inspect_err(|_| {
        let _ = child.kill();
    })?;
    shared.process.store(child.id(), Ordering::Relaxed);
    child.wait()?;
    // Il ne dit pas pourquoi il échoue : pas de fichier, c'est tout.
    std::fs::read_dir(&out)?.flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "pdf")).ok_or_else(|| anyhow!("office_open"))
}

/// Convertisseur simulé, pour les essais de l'interface : deux pages, sans Office.
pub mod fake {
    use super::*;

    pub fn tools(_: Kind) -> Vec<Tool> {
        vec![Tool::Office, Tool::LibreOffice]
    }

    /// « long » attend l'arrêt ; « protege » et « abime » échouent. Une page de moins avec LibreOffice, et
    /// quand la largeur est ajustée : l'essai voit ainsi les réglages reçus.
    pub fn convert(source: &Path, target: &Path, how: How, stop: &AtomicBool) -> Result<usize> {
        let name = source.file_name().unwrap_or_default().to_string_lossy().to_string();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(if name.contains("long") { 60_000 } else { 600 }) {
            if stop.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if name.contains("protege") {
            bail!("office_password");
        }
        if name.contains("abime") {
            bail!("office_open : fichier endommagé");
        }
        let pages = 3 - (how.tool == Tool::LibreOffice) as usize - how.one_page_wide as usize;
        let mut doc = lopdf::Document::with_version("1.7");
        let tree = doc.new_object_id();
        let kids: Vec<lopdf::Object> = (0..pages)
            .map(|_| doc.add_object(lopdf::dictionary! { "Type" => "Page", "Parent" => tree, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()] }).into())
            .collect();
        doc.objects.insert(tree, lopdf::dictionary! { "Type" => "Pages", "Count" => pages as i64, "Kids" => kids }.into());
        let root = doc.add_object(lopdf::dictionary! { "Type" => "Catalog", "Pages" => tree });
        doc.trailer.set("Root", root);
        crate::atomic_write(target, |f| Ok(doc.save_to(&mut std::io::BufWriter::new(f)).map(|_| ())?))?;
        Ok(pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_addresses_keep_spaces_and_accents() {
        assert_eq!(url(Path::new(r"C:\Données perso\a+b")), "file:///C:/Donn%C3%A9es%20perso/a%2Bb");
        assert_eq!(url(Path::new(r"\\?\C:\x")), "file:///C:/x");
    }

    #[test]
    fn kinds_follow_the_extension() {
        assert_eq!(["a.DOCX", "a.ods", "a.b.ppt", "a.pdf", "docx"].map(|p| kind(Path::new(p))), [Some(Kind::Word), Some(Kind::Excel), Some(Kind::PowerPoint), None, None]);
    }
}
