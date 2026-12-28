//! Imprimante « PDFReader » : imprimer depuis n'importe quel logiciel donne un PDF, que PDFReader propose d'enregistrer.
//!
//! Le pilote est celui de Windows (« Microsoft Print To PDF »). Son port est un tuyau nommé, au bout duquel un petit
//! processus sans fenêtre (`--print-watch`, lancé à l'ouverture de session) range chaque impression dans un dossier d'attente, puis
//! réveille PDFReader. Ajouter ou retirer une imprimante demande l'accord d'un administrateur : c'est le même programme, relancé
//! avec cette autorisation (`--printer-add`, `--printer-remove`), qui ne fait que cela.
//!
//! Seul le compte qui a ajouté l'imprimante peut s'en servir : sur un ordinateur partagé, l'impression d'une autre personne
//! arriverait sinon dans son PDFReader à lui.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::io::FromRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use tauri::State;
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PRINTER_NAME, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Graphics::Printing::{
    AddPrinterW, ClosePrinter, DeletePrinter, GetPrinterW, OpenPrinterW, PRINTER_ACCESS_RIGHTS, PRINTER_ALL_ACCESS, PRINTER_ATTRIBUTE_LOCAL, PRINTER_DEFAULTSW, PRINTER_HANDLE, PRINTER_INFO_2W, SERVER_ACCESS_ADMINISTER, XcvDataW,
};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW};
use windows::Win32::Security::{GetTokenInformation, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_INBOUND};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::{CreateEventW, EVENT_MODIFY_STATE, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenEventW, OpenProcessToken, SetEvent, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

const DRIVER: &str = "Microsoft Print To PDF";
/// Impressions en attente d'être enregistrées, dans le dossier de données.
pub const FOLDER: &str = "impressions";
const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("PDFReader Imprimante");
const STOP: PCWSTR = w!("Local\\pdfreader-print-watch");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Attente entre l'arrêt demandé et la fin des impressions en cours de réception.
const LAST_JOBS: Duration = Duration::from_secs(20);

/// Nom de l'imprimante ; un essai peut en prendre un autre.
fn name() -> String {
    std::env::var("PDFREADER_PRINTER").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "PDFReader".into())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Identifiant Windows du compte courant (« S-1-5-21-… »).
fn account() -> Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        // Tampon aligné comme la structure lue.
        let mut buf = [0u64; 32];
        let mut n = 0;
        let read = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), size_of_val(&buf) as u32, &mut n);
        let _ = CloseHandle(token);
        read?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
        let sid = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid?)
    }
}

/// Port de l'imprimante de ce compte.
fn port(sid: &str) -> String {
    use sha2::{Digest, Sha256};
    let mark: String = Sha256::digest(sid.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!(r"\\.\pipe\pdfreader-imprimante-{mark}")
}

/// Imprimante ouverte, refermée toute seule.
struct Opened(PRINTER_HANDLE);

impl Drop for Opened {
    fn drop(&mut self) {
        unsafe {
            let _ = ClosePrinter(self.0);
        }
    }
}

fn open(name: &str, access: Option<PRINTER_ACCESS_RIGHTS>) -> windows::core::Result<Opened> {
    let mut h = PRINTER_HANDLE::default();
    let rights = access.map(|a| PRINTER_DEFAULTSW { DesiredAccess: a, ..Default::default() });
    unsafe { OpenPrinterW(&HSTRING::from(name), &mut h, rights.as_ref().map(|r| r as *const _))? };
    Ok(Opened(h))
}

/// Port d'une imprimante installée ; `None` : elle n'existe pas.
fn port_of(name: &str) -> Result<Option<String>> {
    let printer = match open(name, None) {
        Ok(p) => p,
        Err(e) if e.code() == ERROR_INVALID_PRINTER_NAME.to_hresult() => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut n = 0;
    unsafe {
        let _ = GetPrinterW(printer.0, 2, None, &mut n);
        if n == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let mut buf = vec![0u64; (n as usize).div_ceil(8)];
        let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), n as usize);
        GetPrinterW(printer.0, 2, Some(bytes), &mut n)?;
        Ok(Some((*buf.as_ptr().cast::<PRINTER_INFO_2W>()).pPortName.to_string()?))
    }
}

/// Demande au moniteur « Port local » : `AddPort` ou `DeletePort`. Renvoie le code de Windows.
fn local_port(what: PCWSTR, port: &str) -> Result<u32> {
    let monitor = open(",XcvMonitor Local Port", Some(SERVER_ACCESS_ADMINISTER))?;
    let input: Vec<u8> = wide(port).iter().flat_map(|c| c.to_le_bytes()).collect();
    let (mut needed, mut status) = (0, 0);
    unsafe { XcvDataW(HANDLE(monitor.0.Value as _), what, Some(&input), None, &mut needed, Some(&mut status)).ok()? };
    Ok(status)
}

/// Qui peut imprimer : ce compte, les applications du Store qu'il utilise, les administrateurs, Windows (dont le service d'impression).
fn rights(sid: &str) -> String {
    format!(
        "O:BAG:SYD:(A;;SWRC;;;{sid})(A;OIIO;RPWPSDRCWDWO;;;{sid})(A;;SWRC;;;AC)(A;CIIO;GX;;;AC)(A;OIIO;GA;;;AC)\
         (A;;LCSWDTSDRCWDWO;;;BA)(A;OICIIO;GA;;;BA)(A;;LCSWDTSDRCWDWO;;;SY)(A;OICIIO;GA;;;SY)\
         (A;;LCSWDTSDRCWDWO;;;S-1-5-99-216390572-1995538116-3857911515-2404958512-2623887229)(A;OICIIO;GA;;;S-1-5-99-216390572-1995538116-3857911515-2404958512-2623887229)"
    )
}

/// Ajoute le port et l'imprimante (processus administrateur).
fn add(name: &str, sid: &str) -> Result<()> {
    let port = port(sid);
    match port_of(name)? {
        Some(p) if p == port => return Ok(()),
        // Une imprimante de ce nom qui n'est pas la nôtre : on n'y touche pas.
        Some(_) => bail!("printer_name"),
        None => {}
    }
    // Un port resté d'une installation précédente est repris ; un vrai refus se verra à la création de l'imprimante.
    let said = local_port(w!("AddPort"), &port)?;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(rights(sid)), 1, &mut descriptor, None)? };
    let texts = [name, &port, DRIVER, "winprint", "RAW", "Enregistrer en PDF avec PDFReader"].map(wide);
    let text = |i: usize| PWSTR(texts[i].as_ptr().cast_mut());
    let info = PRINTER_INFO_2W {
        pPrinterName: text(0),
        pPortName: text(1),
        pDriverName: text(2),
        pPrintProcessor: text(3),
        pDatatype: text(4),
        pComment: text(5),
        pSecurityDescriptor: descriptor,
        Attributes: PRINTER_ATTRIBUTE_LOCAL,
        ..Default::default()
    };
    unsafe {
        let made = AddPrinterW(PCWSTR::null(), 2, (&raw const info).cast());
        LocalFree(Some(HLOCAL(descriptor.0)));
        match made {
            Ok(h) => {
                let _ = ClosePrinter(PRINTER_HANDLE { Value: h.0 as _ });
                Ok(())
            }
            Err(e) => {
                let _ = local_port(w!("DeletePort"), &port);
                Err(anyhow!(e).context(format!("port : {said}")))
            }
        }
    }
}

/// Retire l'imprimante et son port (processus administrateur) ; les autres imprimantes ne sont pas touchées.
fn remove(name: &str, sid: &str) -> Result<()> {
    let port = port(sid);
    if port_of(name)?.is_some_and(|p| p == port) {
        let printer = open(name, Some(PRINTER_ALL_ACCESS))?;
        unsafe { DeletePrinter(printer.0)? };
    }
    // Le service d'impression rend le port un instant après.
    for _ in 0..20 {
        if matches!(local_port(w!("DeletePort"), &port)?, 0 | 1796) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Codes de sortie du processus administrateur, repris par l'application.
const REASONS: [(i32, &str); 3] = [(2, "printer_name"), (3, "printer_driver"), (4, "printer_failed")];

/// `--printer-add <compte> <nom>` et `--printer-remove <compte> <nom>`.
pub fn elevated(args: &[String]) -> i32 {
    let (Some(what), Some(sid), Some(name)) = (args.first(), args.get(1), args.get(2)) else { return 4 };
    let sound = sid.starts_with("S-1-") && sid.len() < 200 && sid[4..].chars().all(|c| c.is_ascii_digit() || c == '-');
    if !sound || name.is_empty() || name.len() > 100 || name.contains(['\\', ',', '!']) {
        return 4;
    }
    let done = if what == "--printer-add" { add(name, sid) } else { remove(name, sid) };
    let Err(e) = done else { return 0 };
    // ERROR_UNKNOWN_PRINTER_DRIVER : la fonction « Impression au format PDF » de Windows est désactivée.
    let driver = e.downcast_ref::<windows::core::Error>().is_some_and(|w| w.code().0 as u32 & 0xffff == 1797);
    if driver { 3 } else if e.to_string() == "printer_name" { 2 } else { 4 }
}

/// Relance ce programme en administrateur : Windows demande l'accord. Attend la fin.
fn ask_admin(what: &str) -> Result<()> {
    let exe = HSTRING::from(std::env::current_exe()?.as_path());
    let args = HSTRING::from(format!("{what} {} \"{}\"", account()?, name()));
    let mut run = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut run) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                bail!("printer_refused");
            }
            return Err(e.into());
        }
        let mut code = 4;
        WaitForSingleObject(run.hProcess, INFINITE);
        let _ = GetExitCodeProcess(run.hProcess, &mut code);
        let _ = CloseHandle(run.hProcess);
        match code {
            0 => Ok(()),
            c => bail!(REASONS.iter().find(|r| r.0 == c as i32).map_or("printer_failed", |r| r.1)),
        }
    }
}

// ------------------------------------------------------------------ Veilleur

/// Programme lancé à l'ouverture de session par l'imprimante, s'il y en a une.
fn at_login() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, RUN_VALUE, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

fn set_at_login(on: bool) -> Result<()> {
    unsafe {
        if on {
            let line = wide(&format!("\"{}\" --print-watch", std::env::current_exe()?.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN, RUN_VALUE, REG_SZ.0, Some(line.as_ptr().cast()), (line.len() * 2) as u32).ok()?;
        } else {
            let said = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_VALUE);
            if said != ERROR_FILE_NOT_FOUND {
                said.ok()?;
            }
        }
    }
    Ok(())
}

fn start_watch() -> Result<()> {
    Command::new(std::env::current_exe()?).arg("--print-watch").creation_flags(CREATE_NO_WINDOW).spawn()?;
    Ok(())
}

/// Arrête le veilleur et attend qu'il ait fini de recevoir ; sans effet s'il ne tourne pas.
fn stop_watch() {
    for _ in 0..=(LAST_JOBS.as_millis() / 100) + 20 {
        unsafe {
            let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, STOP) else { return };
            let _ = SetEvent(e);
            let _ = CloseHandle(e);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Reçoit une impression jusqu'au bout. Une impression coupée ou vide n'est pas gardée.
fn receive(mut pipe: File, folder: &Path) -> Result<bool> {
    std::fs::create_dir_all(folder)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let part = folder.join(format!("{id}.part"));
    let kept = (|| {
        let mut f = File::options().read(true).write(true).create_new(true).open(&part)?;
        std::io::copy(&mut pipe, &mut f)?;
        f.flush()?;
        whole(&mut f)
    })();
    if !matches!(kept, Ok(true)) {
        let _ = std::fs::remove_file(&part);
        return kept;
    }
    std::fs::rename(&part, folder.join(format!("{id}.pdf")))?;
    Ok(true)
}

/// PDF complet : son début et sa fin sont là.
fn whole(f: &mut File) -> Result<bool> {
    let size = f.seek(SeekFrom::End(0))?;
    let mut head = [0u8; 5];
    f.seek(SeekFrom::Start(0))?;
    if size < 64 || f.read_exact(&mut head).is_err() || &head != b"%PDF-" {
        return Ok(false);
    }
    f.seek(SeekFrom::Start(size.saturating_sub(1024)))?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail)?;
    Ok(tail.windows(5).any(|w| w == b"%%EOF"))
}

/// Tient le tuyau ouvert et reçoit les impressions, plusieurs à la fois s'il le faut. Ne revient que sur une erreur.
fn serve(pipe: &str, folder: &Path, busy: &Arc<AtomicUsize>, arrived: impl Fn() + Clone + Send + 'static) -> Result<()> {
    let path = HSTRING::from(pipe);
    let mut first = true;
    loop {
        // Le premier exige d'être seul : un autre programme qui tiendrait déjà ce nom recevrait les impressions.
        let alone = if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
        let h = unsafe { CreateNamedPipeW(&path, PIPE_ACCESS_INBOUND | alone, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 0, 1 << 16, 0, None) };
        if h.is_invalid() {
            return Err(windows::core::Error::from_thread()).context("tuyau de l'imprimante");
        }
        first = false;
        let connected = unsafe { ConnectNamedPipe(h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED };
        let file = unsafe { File::from_raw_handle(h.0) };
        if !connected {
            continue;
        }
        busy.fetch_add(1, Ordering::SeqCst);
        let (folder, busy, arrived) = (folder.to_path_buf(), busy.clone(), arrived.clone());
        std::thread::spawn(move || {
            let kept = receive(file, &folder);
            busy.fetch_sub(1, Ordering::SeqCst);
            if matches!(kept, Ok(true)) {
                arrived();
            }
        });
    }
}

/// Dossier de données sans passer par Tauri : le veilleur n'a pas d'interface.
fn data_folder() -> Option<PathBuf> {
    match std::env::var("PDFREADER_DATA_DIR") {
        Ok(d) if !d.trim().is_empty() => Some(PathBuf::from(d)),
        _ => Some(PathBuf::from(std::env::var_os("APPDATA")?).join("app.pdfreader.desktop")),
    }
}

/// `--print-watch` : une seule fois par session Windows.
pub fn watch() {
    let Ok(stop) = (unsafe { CreateEventW(None, true, false, STOP) }) else { return };
    if unsafe { GetLastError() } == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
        return;
    }
    let (Some(folder), Ok(sid)) = (data_folder(), account()) else { return };
    let pipe = std::env::var("PDFREADER_PRINTER_PIPE").unwrap_or_else(|_| port(&sid));
    let busy = Arc::new(AtomicUsize::new(0));
    let count = busy.clone();
    std::thread::spawn(move || {
        let _ = serve(&pipe, &folder.join(FOLDER), &count, || {
            // Ouvre PDFReader, ou réveille celui qui est ouvert.
            if let Ok(exe) = std::env::current_exe() {
                let _ = Command::new(exe).arg("--printed").spawn();
            }
        });
        std::process::exit(1);
    });
    unsafe { WaitForSingleObject(stop, INFINITE) };
    for _ in 0..LAST_JOBS.as_millis() / 100 {
        if busy.load(Ordering::SeqCst) == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Étapes de l'installeur. `--print-pause` : le veilleur rend la main pendant une mise à jour ; `--print-resume` : il repart ;
/// `--print-forget` : PDFReader est désinstallé, l'imprimante part avec lui.
pub fn setup(what: &str) {
    match what {
        "--print-pause" => stop_watch(),
        "--print-resume" if at_login() => {
            let _ = set_at_login(true).and_then(|()| start_watch());
        }
        "--print-forget" => {
            stop_watch();
            let _ = set_at_login(false);
            if installed() {
                let _ = ask_admin("--printer-remove");
            }
        }
        _ => {}
    }
}

fn installed() -> bool {
    if crate::e2e_enabled() {
        return false;
    }
    let (Ok(sid), Ok(Some(p))) = (account(), port_of(&name())) else { return false };
    p == port(&sid)
}

/// À l'ouverture de PDFReader : le veilleur est relancé s'il s'était arrêté.
pub fn wake() {
    if !at_login() {
        return;
    }
    match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, STOP) } {
        Ok(e) => unsafe {
            let _ = CloseHandle(e);
        },
        Err(_) => {
            let _ = start_watch();
        }
    }
}

// ------------------------------------------------------------------ Commandes

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrinterState {
    /// Faux dans la version du Microsoft Store : un paquet ne peut pas ajouter d'imprimante.
    offered: bool,
    installed: bool,
    name: String,
}

#[tauri::command]
pub async fn printer_state() -> PrinterState {
    // Le service d'impression peut répondre lentement : hors du fil de l'interface.
    let installed = crate::scan::apart(|| Ok(installed())).await.unwrap_or(false);
    PrinterState { offered: !crate::from_store(), installed, name: name() }
}

/// Ajoute ou retire l'imprimante. Windows demande l'accord d'un administrateur.
#[tauri::command]
pub async fn printer_set(on: bool) -> Result<(), String> {
    if crate::from_store() || crate::e2e_enabled() {
        return Err("printer_failed".into());
    }
    crate::scan::apart(move || {
        if on {
            ask_admin("--printer-add")?;
            set_at_login(true)?;
            start_watch()
        } else {
            ask_admin("--printer-remove")?;
            set_at_login(false)?;
            stop_watch();
            Ok(())
        }
    })
    .await
}

/// Impression reçue, pas encore enregistrée.
#[derive(Serialize)]
pub struct Printed {
    id: String,
    /// Nom de fichier proposé, sans extension.
    name: String,
}

/// Nom proposé d'après celui que le logiciel a donné au document imprimé.
pub fn file_name(title: &str) -> String {
    let mut s = title.trim();
    for app in ["Microsoft Word - ", "Microsoft Excel - ", "Microsoft PowerPoint - "] {
        s = s.strip_prefix(app).unwrap_or(s);
    }
    // Un chemin ou une adresse : la dernière partie.
    if s.contains(":\\") || s.starts_with("http://") || s.starts_with("https://") {
        s = s.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(s);
    }
    if let Some((base, ext)) = s.rsplit_once('.')
        && ["pdf", "doc", "docx", "docm", "odt", "rtf", "txt", "xls", "xlsx", "xlsm", "ods", "csv", "ppt", "pptx", "odp", "htm", "html", "png", "jpg", "jpeg"].contains(&ext.to_lowercase().as_str())
    {
        s = base;
    }
    let clean: String = s.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).take(120).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').to_string()
}

fn waiting(data: &crate::DataDir, id: &str) -> Result<PathBuf, String> {
    if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("impression inconnue".into());
    }
    Ok(data.0.join(FOLDER).join(format!("{id}.pdf")))
}

/// Impressions en attente, de la plus ancienne à la plus récente.
#[tauri::command]
pub async fn printed_list(data: State<'_, crate::DataDir>) -> Result<Vec<Printed>, String> {
    let folder = data.0.join(FOLDER);
    crate::scan::apart(move || {
        let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|f| f.path().extension().is_some_and(|e| e == "pdf"))
            .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
            .collect();
        found.sort();
        Ok(found
            .into_iter()
            .filter_map(|(_, p)| {
                let title = std::fs::read(&p).ok().and_then(|b| pdfreader_engine::pages::title(&b)).unwrap_or_default();
                Some(Printed { id: p.file_stem()?.to_str()?.to_string(), name: file_name(&title) })
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn printed_save(id: String, path: String, data: State<'_, crate::DataDir>) -> Result<(), String> {
    let (from, target) = (waiting(&data, &id)?, crate::pdf_target(&path)?);
    let saved = crate::scan::apart(move || {
        let bytes = std::fs::read(&from)?;
        pdfreader_engine::atomic_write(&target, |f| Ok(f.write_all(&bytes)?))?;
        let _ = std::fs::remove_file(from);
        Ok(())
    });
    saved.await.map_err(crate::scan::locked_target)
}

#[tauri::command]
pub async fn printed_drop(id: String, data: State<'_, crate::DataDir>) -> Result<(), String> {
    std::fs::remove_file(waiting(&data, &id)?).map_err(|e| e.to_string())
}

/// Tests : fait passer un fichier par le vrai tuyau, comme le service d'impression.
#[tauri::command]
pub async fn e2e_print(path: String, data: State<'_, crate::DataDir>) -> Result<(), String> {
    if !crate::e2e_enabled() {
        return Err("tests seulement".into());
    }
    let folder = data.0.join(FOLDER);
    crate::scan::apart(move || through_pipe(&std::fs::read(path)?, &folder)).await
}

fn through_pipe(bytes: &[u8], folder: &Path) -> Result<()> {
    let pipe = format!(r"\\.\pipe\pdfreader-essai-{}", uuid::Uuid::new_v4().simple());
    let (name, folder) = (pipe.clone(), folder.to_path_buf());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = serve(&name, &folder, &Arc::default(), move || {
            let _ = tx.send(());
        });
    });
    for _ in 0..100 {
        if let Ok(mut f) = File::options().write(true).open(&pipe) {
            f.write_all(bytes)?;
            drop(f);
            return rx.recv_timeout(Duration::from_secs(20)).context("impression non gardée");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    bail!("tuyau introuvable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_titles() {
        for (title, name) in [
            ("Facture fictive", "Facture fictive"),
            ("Microsoft Word - Lettre.docx", "Lettre"),
            (r"C:\Dossier\notes.txt", "notes"),
            ("https://exemple.test/recette/", "recette"),
            ("Devis 3/4 : <été>?", "Devis 3 4 été"),
            ("Version 2.5", "Version 2.5"),
            ("  ", ""),
        ] {
            assert_eq!(file_name(title), name, "{title}");
        }
    }

    #[test]
    fn jobs_through_the_pipe() {
        let folder = std::env::temp_dir().join(format!("pdfreader-print-{}", uuid::Uuid::new_v4().simple()));
        let mut pdf = b"%PDF-1.7\n".to_vec();
        pdf.extend(std::iter::repeat_n(b'x', 300_000));
        // Coupée avant la fin : pas gardée, et rien ne reste derrière.
        assert!(through_pipe_short(&pdf, &folder));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        pdf.extend(b"\n%%EOF\n");
        through_pipe(&pdf, &folder).unwrap();
        let files: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(files[0].path()).unwrap(), pdf);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Même réception, sans passer par le délai d'attente.
    fn through_pipe_short(bytes: &[u8], folder: &Path) -> bool {
        std::fs::create_dir_all(folder).unwrap();
        let source = folder.join("source");
        std::fs::write(&source, bytes).unwrap();
        let kept = receive(File::open(&source).unwrap(), folder).unwrap();
        std::fs::remove_file(source).unwrap();
        !kept
    }

    #[test]
    fn port_belongs_to_the_account() {
        let sid = account().unwrap();
        assert!(sid.starts_with("S-1-5-"));
        assert_ne!(port(&sid), port("S-1-5-21-1"));
        let mut d = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(rights(&sid)), 1, &mut d, None).unwrap() };
        unsafe { LocalFree(Some(HLOCAL(d.0))) };
    }
}
