//! Créer un PDF depuis une page web, avec le navigateur que Windows met à disposition des applications (WebView2).
//!
//! La page est chargée par un processus à part (`--web-page`), dans une session vide effacée ensuite : elle ne voit rien de
//! PDFReader, ni les cookies du navigateur, et ne peut ni télécharger, ni ouvrir de fenêtre, ni lire un fichier.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::protocol::Created;

/// Temps laissé à la page pour se charger, images comprises ; passé ce délai, elle est prise telle quelle si elle s'affiche.
const LOAD: Duration = Duration::from_secs(60);
/// Sans aucune réponse du site au bout de ce temps, la page est demandée une seconde fois.
const SILENCE: Duration = Duration::from_secs(12);
/// Au-delà, le processus est arrêté.
const LIMIT: Duration = Duration::from_secs(150);

pub struct WebDesk {
    folder: PathBuf,
    busy: Mutex<()>,
    stop: AtomicBool,
}

impl WebDesk {
    pub fn new(folder: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&folder);
        WebDesk { folder, busy: Mutex::default(), stop: AtomicBool::new(false) }
    }
}

/// Page demandée. Dimensions du papier en points.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebPage {
    pub url: String,
    pub width: f64,
    pub height: f64,
    /// Couleurs et images de fond.
    pub backgrounds: bool,
    /// Titre, adresse et date en haut et en bas des pages.
    pub header: bool,
}

#[derive(Serialize, Deserialize)]
struct Job {
    page: WebPage,
    /// Dossier de la session, vide.
    session: PathBuf,
    target: PathBuf,
}

/// Seules les pages du web : jamais un fichier de l'ordinateur.
fn is_web(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Erreurs : « web_address », « web_busy », « web_unreachable », « web_status : 404 », « web_file »,
/// « web_is_pdf », « web_failed », « cancelled ».
#[tauri::command]
pub async fn web_create(page: WebPage, path: String, app: AppHandle) -> Result<Created, String> {
    let target = crate::pdf_target(&path)?;
    if !is_web(&page.url) || page.url.len() > 4096 || page.url.chars().any(|c| c.is_control() || c == ' ') {
        return Err("web_address".into());
    }
    if ![page.width, page.height].iter().all(|v| (72.0..=14_400.0).contains(v)) {
        return Err("format de page refusé".into());
    }
    app.state::<WebDesk>().stop.store(false, Ordering::Relaxed);
    let made = crate::scan::apart(move || {
        let desk = app.state::<WebDesk>();
        let Ok(_one) = desk.busy.try_lock() else { bail!("web_busy") };
        let folder = desk.folder.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&folder)?;
        let made = convert(page, &folder, &target, &desk.stop);
        // Le navigateur met un instant à rendre ses fichiers : le ménage se fait sans faire attendre.
        std::thread::spawn(move || {
            for _ in 0..50 {
                if std::fs::remove_dir_all(&folder).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        made
    });
    made.await.map_err(crate::scan::locked_target)
}

#[tauri::command]
pub fn web_cancel(desk: State<'_, WebDesk>) {
    desk.stop.store(true, Ordering::Relaxed);
}

fn convert(page: WebPage, folder: &Path, target: &Path, stop: &AtomicBool) -> Result<Created> {
    let made = folder.join("page.pdf");
    let mut cmd = Command::new(std::env::current_exe()?);
    // Réglages qui changeraient de session, ou de navigateur, sans qu'on le voie.
    for name in ["WEBVIEW2_USER_DATA_FOLDER", "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER"] {
        cmd.env_remove(name);
    }
    cmd.arg("--web-page").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let job = serde_json::to_vec(&Job { page, session: folder.join("session"), target: made.clone() })?;
    child.stdin.take().context("entrée")?.write_all(&job)?;
    let start = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        let stopped = stop.load(Ordering::Relaxed);
        if stopped || start.elapsed() > LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            bail!(if stopped { "cancelled" } else { "web_unreachable" });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut said = String::new();
    child.stdout.take().context("sortie")?.read_to_string(&mut said)?;
    match said.trim() {
        "ok" => {}
        "" => bail!("web_failed"),
        other => bail!("{}", other.to_owned()),
    }
    let bytes = std::fs::read(&made).map_err(|_| anyhow!("web_failed"))?;
    let pages = pdfreader_engine::pages::count(&bytes);
    if pages == 0 {
        bail!("web_failed");
    }
    pdfreader_engine::atomic_write(target, |f| Ok(f.write_all(&bytes)?))?;
    Ok(Created { pages, missing: 0 })
}

/* ------------------------------------------------------------------ le processus à part */

pub fn main() {
    let mut text = String::new();
    let _ = std::io::stdin().read_to_string(&mut text);
    let said = match serde_json::from_str::<Job>(&text) {
        Ok(job) => browser::print(&job).map_or_else(|e| e.to_string(), |()| "ok".into()),
        Err(_) => "web_failed".into(),
    };
    print!("{said}");
    let _ = std::io::stdout().flush();
}

mod browser {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::time::Instant;

    use anyhow::{Context, Result, anyhow, bail};
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::*;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

    use super::{Job, LOAD, SILENCE, is_web};

    /// Fait défiler la page (les images n'arrivent souvent qu'à leur tour), attend images et polices ; dit où elle en est.
    const SETTLE: &str = r#"(() => {
      if (!window.__pdf) {
        const s = window.__pdf = { done: false };
        (async () => {
          const wait = (ms) => new Promise((r) => setTimeout(r, ms));
          for (const i of document.images) i.loading = "eager";
          for (let y = 0; y < Math.min(document.documentElement.scrollHeight, 80000); y += Math.max(innerHeight, 200)) { scrollTo(0, y); await wait(60); }
          scrollTo(0, 0);
          const late = [...document.images].filter((i) => !i.complete).map((i) => new Promise((r) => { i.addEventListener("load", r); i.addEventListener("error", r); }));
          await Promise.race([Promise.all([...late, document.fonts.ready]), wait(10000)]);
          await wait(300);
          s.done = true;
        })();
      }
      return document.contentType === "application/pdf" ? "pdf" : window.__pdf.done ? "done" : "wait";
    })()"#;

    fn failed(e: impl std::fmt::Display) -> anyhow::Error {
        anyhow!("web_failed : {e}")
    }

    /// Traite les messages de Windows jusqu'à la réponse, ou jusqu'à l'heure dite.
    fn pump<T>(rx: &mpsc::Receiver<T>, until: Instant) -> Option<T> {
        // Réveille la boucle même quand rien ne se passe.
        let timer = unsafe { SetTimer(None, 0, 50, None) };
        let mut msg = MSG::default();
        let got = loop {
            if let Ok(v) = rx.try_recv() {
                break Some(v);
            }
            if Instant::now() > until || unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
                break None;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        };
        let _ = unsafe { KillTimer(None, timer) };
        got
    }

    /// Adresse sans son ancre, qui ne part jamais au site.
    fn bare(url: &str) -> String {
        url.split('#').next().unwrap_or_default().to_owned()
    }

    /// Texte rendu par WebView2, à libérer.
    fn text(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
        let mut p = PWSTR::null();
        if get(&mut p).is_err() {
            return String::new();
        }
        CoTaskMemPWSTR::from(p).to_string()
    }

    fn run(view: &ICoreWebView2, script: &str, until: Instant) -> Result<String> {
        let (tx, rx) = mpsc::channel();
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, json| {
            let _ = tx.send(json);
            Ok(())
        }));
        unsafe { view.ExecuteScript(&HSTRING::from(script), &done) }.map_err(failed)?;
        pump(&rx, until).context("web_unreachable")
    }

    pub fn print(job: &Job) -> Result<()> {
        let until = Instant::now() + LOAD;
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().map_err(failed)?;
        // Fenêtre jamais montrée, large comme un écran ordinaire.
        let window: HWND = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), PCWSTR::null(), WS_POPUP, 0, 0, 1280, 1600, None, None, None, None) }.map_err(failed)?;

        let (tx, rx) = mpsc::channel();
        let made = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |code, env| {
            let _ = tx.send(code.map(|()| env));
            Ok(())
        }));
        unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(job.session.as_path()), None, &made) }.map_err(failed)?;
        let env = pump(&rx, until).context("web_failed")?.map_err(failed)?.context("web_failed")?;

        let env: ICoreWebView2Environment10 = env.cast().map_err(failed)?;
        let options = unsafe { env.CreateCoreWebView2ControllerOptions() }.map_err(failed)?;
        unsafe { options.SetIsInPrivateModeEnabled(true) }.map_err(failed)?;
        let (tx, rx) = mpsc::channel();
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |code, c| {
            let _ = tx.send(code.map(|()| c));
            Ok(())
        }));
        unsafe { env.CreateCoreWebView2ControllerWithOptions(window, &options, &made) }.map_err(failed)?;
        let controller = pump(&rx, until).context("web_failed")?.map_err(failed)?.context("web_failed")?;
        let view = unsafe {
            controller.SetBounds(RECT { left: 0, top: 0, right: 1280, bottom: 1600 }).map_err(failed)?;
            controller.CoreWebView2().map_err(failed)?
        };
        let said = shoot(&env, &view, job, until);
        let _ = unsafe { controller.Close() };
        said
    }

    /// Rien n'a encore remplacé la page vide du départ.
    fn empty(view: &ICoreWebView2) -> bool {
        run(view, "location.href", Instant::now() + std::time::Duration::from_secs(2)).map_or(true, |url| url.trim_matches('"') == "about:blank")
    }

    fn shoot(env: &ICoreWebView2Environment10, view: &ICoreWebView2, job: &Job, until: Instant) -> Result<()> {
        let mut token = 0;
        let (tx, rx) = mpsc::channel::<std::result::Result<(), String>>();
        let url = HSTRING::from(job.page.url.as_str());
        // Le site a répondu, quoi qu'il dise.
        let heard = Rc::new(Cell::new(false));
        // Demande en cours : la fin d'une demande abandonnée ne compte pas.
        let current = Rc::new(Cell::new(0u64));
        unsafe {
            let s = view.Settings().map_err(failed)?;
            s.SetAreDefaultScriptDialogsEnabled(false).map_err(failed)?;
            s.SetIsWebMessageEnabled(false).map_err(failed)?;
            s.SetAreHostObjectsAllowed(false).map_err(failed)?;
            s.SetAreDevToolsEnabled(false).map_err(failed)?;

            // Adresse de la page elle-même, redirections suivies.
            let main = Rc::new(RefCell::new(String::new()));
            let (at, now) = (main.clone(), current.clone());
            let starting = NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(a) = args {
                    let mut id = 0;
                    a.NavigationId(&mut id)?;
                    now.set(id);
                    let url = text(|p| a.Uri(p));
                    if !is_web(&url) {
                        a.SetCancel(true)?;
                    }
                    *at.borrow_mut() = bare(&url);
                }
                Ok(())
            }));
            view.add_NavigationStarting(&starting, &mut token).map_err(failed)?;

            let popup = NewWindowRequestedEventHandler::create(Box::new(|_, args| args.map_or(Ok(()), |a| a.SetHandled(true))));
            view.add_NewWindowRequested(&popup, &mut token).map_err(failed)?;

            // Micro, caméra, position, notifications : refusés.
            let asked = PermissionRequestedEventHandler::create(Box::new(|_, args| args.map_or(Ok(()), |a| a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY))));
            view.add_PermissionRequested(&asked, &mut token).map_err(failed)?;

            // Un fichier à télécharger n'est pas une page. Le navigateur l'annonce ici ou par la réponse du site (plus bas), dans un
            // ordre qui change d'une fois à l'autre ; la page, elle, finit seulement « interrompue ».
            let (at, file) = (main.clone(), tx.clone());
            let download = DownloadStartingEventHandler::create(Box::new(move |_, args| {
                let Some(a) = args else { return Ok(()) };
                a.SetCancel(true)?;
                let what = a.DownloadOperation()?;
                let own = bare(&text(|p| what.Uri(p))) == *at.borrow();
                if own {
                    let _ = file.send(Err("web_file".into()));
                }
                Ok(())
            }));
            view.cast::<ICoreWebView2_4>().map_err(failed)?.add_DownloadStarting(&download, &mut token).map_err(failed)?;

            // Le site a répondu, et par quoi.
            let answered = Rc::new(Cell::new(false));
            let (seen, any, file) = (answered.clone(), heard.clone(), tx.clone());
            let replied = WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(a) = args else { return Ok(()) };
                let request = a.Request()?;
                if bare(&text(|p| request.Uri(p))) != *main.borrow() {
                    return Ok(());
                }
                any.set(true);
                let reply = a.Response()?;
                let mut status = 0;
                reply.StatusCode(&mut status)?;
                if (200..300).contains(&status) {
                    seen.set(true);
                    let headers = reply.Headers()?;
                    if text(|p| headers.GetHeader(w!("Content-Disposition"), p)).trim_start().to_ascii_lowercase().starts_with("attachment") {
                        let _ = file.send(Err("web_file".into()));
                    }
                }
                Ok(())
            }));
            view.cast::<ICoreWebView2_2>().map_err(failed)?.add_WebResourceResponseReceived(&replied, &mut token).map_err(failed)?;

            let now = current.clone();
            let loaded = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let Some(a) = args else { return Ok(()) };
                let mut id = 0;
                a.NavigationId(&mut id)?;
                if id != now.get() {
                    return Ok(());
                }
                let mut good = BOOL(0);
                a.IsSuccess(&mut good)?;
                let mut status = 0;
                if let Ok(a) = a.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                    a.HttpStatusCode(&mut status)?;
                }
                let mut why = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                a.WebErrorStatus(&mut why)?;
                // Une page qui en charge une autre aussitôt annule la première : on attend la suivante.
                if why == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                    return Ok(());
                }
                let _ = tx.send(if status >= 400 {
                    Err(format!("web_status : {status}"))
                } else if good.as_bool() {
                    Ok(())
                } else if answered.get() && why == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED {
                    Err("web_file".into())
                } else if why == COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN {
                    Err("web_silent".into())
                } else {
                    Err("web_unreachable".into())
                });
                Ok(())
            }));
            view.add_NavigationCompleted(&loaded, &mut token).map_err(failed)?;
            view.Navigate(&url).map_err(|_| anyhow!("web_address"))?;
        }

        // Une page qui n'en finit pas de charger est prise dans l'état où elle est.
        let mut first = pump(&rx, Instant::now() + SILENCE);
        // Il arrive, rarement, que le navigateur reste muet au démarrage sans avoir rien demandé au site.
        if matches!(&first, Some(Err(m)) if m == "web_silent") || (first.is_none() && !heard.get() && empty(view)) {
            current.set(0);
            unsafe { view.Stop().and_then(|()| view.Navigate(&url)) }.map_err(failed)?;
            first = None;
        }
        let answer = first.or_else(|| pump(&rx, until - LOAD / 4));
        if answer.is_none() && empty(view) {
            bail!("web_unreachable");
        }
        if let Some(Err(mut m)) = answer {
            if m == "web_silent" {
                m = "web_unreachable".into();
            }
            // L'interruption arrive parfois avant l'annonce du téléchargement : un instant pour la recevoir.
            if m == "web_unreachable" && let Some(Err(better)) = pump(&rx, Instant::now() + std::time::Duration::from_secs(2)) {
                m = better;
            }
            bail!(m);
        }
        loop {
            match run(view, SETTLE, until)?.trim_matches('"') {
                "pdf" => bail!("web_is_pdf"),
                "done" => break,
                _ if Instant::now() > until => break,
                _ => {}
            }
            let (_keep, quiet) = mpsc::channel::<()>();
            pump(&quiet, Instant::now() + std::time::Duration::from_millis(200));
        }

        let (tx, rx) = mpsc::channel();
        unsafe {
            let s = env.CreatePrintSettings().map_err(failed)?;
            s.SetPageWidth(job.page.width / 72.0).map_err(failed)?;
            s.SetPageHeight(job.page.height / 72.0).map_err(failed)?;
            s.SetShouldPrintBackgrounds(job.page.backgrounds).map_err(failed)?;
            s.SetShouldPrintHeaderAndFooter(job.page.header).map_err(failed)?;
            let done = PrintToPdfCompletedHandler::create(Box::new(move |code, good| {
                let _ = tx.send(code.is_ok() && good);
                Ok(())
            }));
            view.cast::<ICoreWebView2_7>().map_err(failed)?.PrintToPdf(&HSTRING::from(job.target.as_path()), &s, &done).map_err(failed)?;
        }
        match pump(&rx, Instant::now() + LOAD) {
            Some(true) => Ok(()),
            _ => bail!("web_failed"),
        }
    }
}

/* ------------------------------------------------------------------ essais */

/// Petit site servi sur l'ordinateur pendant les essais : une vraie page est chargée, sans rien demander à Internet.
pub mod fake {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    const ARTICLE: &str = r#"<!doctype html><html lang="fr"><meta charset="utf-8"><title>Article d'essai</title>
<style>body{font:18px Arial;background:#fde8c8}p{margin:0 0 700px}</style>
<h1>Article d'essai</h1><p>Premier paragraphe, avec <a href="https://exemple.fr/suite">un lien</a>.</p><p>Au milieu.</p><p>Plus bas.</p><p>Encore plus bas.</p>
<img loading="lazy" width="40" height="40" src="/image.svg" onload="document.getElementById('etat').textContent='Image tardive reçue'">
<div id="etat">Image absente</div><div id="fichier">Rien lu</div><div id="application">Rien vu</div>
<script>
alert("bloquante"); open("/perdu");
fetch("file:///C:/Windows/win.ini").then((r) => r.text()).then(() => { document.getElementById("fichier").textContent = "Fichier lu"; }, () => {});
if (window.__TAURI__ || window.__TAURI_INTERNALS__) document.getElementById("application").textContent = "Application visible";
</script></html>"#;

    fn answer(mut s: TcpStream) -> std::io::Result<()> {
        let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = s.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            got.extend(&buf[..n]);
        }
        let path = String::from_utf8_lossy(&got).split(' ').nth(1).unwrap_or("/").to_string();
        let html = "Content-Type: text/html; charset=utf-8";
        let (status, head, body) = match path.as_str() {
            "/article" => ("200 OK", html, ARTICLE),
            "/redirige" => ("302 Found", "Location: /article", ""),
            "/image.svg" => ("200 OK", "Content-Type: image/svg+xml", r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="teal"/></svg>"#),
            "/fichier" => ("200 OK", "Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=a.bin", "abc"),
            "/deja.pdf" => ("200 OK", "Content-Type: application/pdf", "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj 2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj 3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj\ntrailer<</Root 1 0 R>>"),
            "/lent" => {
                std::thread::sleep(std::time::Duration::from_secs(30));
                return Ok(());
            }
            _ => ("404 Not Found", html, "<h1>Perdu</h1>"),
        };
        write!(s, "HTTP/1.1 {status}\r\n{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    pub fn site() -> std::io::Result<String> {
        let l = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", l.local_addr()?);
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || answer(s));
            }
        });
        Ok(url)
    }
}

/// Tests seulement : adresse du site d'essai.
#[tauri::command]
pub fn e2e_site() -> Result<String, String> {
    if !crate::e2e_enabled() {
        return Err("tests seulement".into());
    }
    fake::site().map_err(|e| e.to_string())
}
