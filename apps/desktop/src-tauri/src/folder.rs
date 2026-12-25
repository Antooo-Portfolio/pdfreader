//! Phase 2, « Rechercher dans un dossier » : liste des PDF d'un dossier, et recherche dans chacun par
//! des processus moteur à part. Un fichier abîmé ne fait tomber que le sien : les documents ouverts
//! dans l'application n'y perdent rien, et l'affichage reste fluide.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::protocol::{Answer, Envelope, Request, read_frame, write_frame};

/// Processus de recherche en même temps, au plus.
const WORKERS: usize = 4;
/// Un lot de pages qui prend plus longtemps : fichier abandonné.
const PATIENCE: Duration = Duration::from_secs(60);
const MAX_FILES: usize = 5000;
/// Un disque entier peut être long à parcourir : la liste s'arrête là.
const LISTING: Duration = Duration::from_secs(30);
#[cfg(windows)]
const MEMORY: usize = 2 << 30;

/// Fichier PDF trouvé dans le dossier.
#[derive(Debug, Serialize, PartialEq)]
pub struct FoundFile {
    pub path: String,
    pub name: String,
    /// Sous-dossier, depuis le dossier choisi (vide : le dossier lui-même).
    pub folder: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Listing {
    pub files: Vec<FoundFile>,
    /// Fichiers laissés dans le nuage (OneDrive…) : les lire les téléchargerait.
    pub online: usize,
    /// Dossiers dont Windows refuse la lecture.
    pub denied: usize,
    /// La liste a été arrêtée avant la fin (trop de fichiers, dossier trop long à parcourir).
    pub truncated: bool,
}

#[cfg(windows)]
fn attributes(m: &std::fs::Metadata) -> u32 {
    std::os::windows::fs::MetadataExt::file_attributes(m)
}
#[cfg(not(windows))]
fn attributes(_: &std::fs::Metadata) -> u32 {
    0
}

/// PDF d'un dossier, dans l'ordre des noms, les sous-dossiers après leur dossier.
pub fn list(root: &Path, deep: bool) -> Result<Listing, String> {
    const SYSTEM: u32 = 0x4;
    const OFFLINE: u32 = 0x1000;
    const RECALL: u32 = 0x40_0000;
    let mut out = Listing::default();
    let start = Instant::now();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if dir == root => return Err(format!("folder_unreadable: {e}")),
            Err(_) => {
                out.denied += 1;
                continue;
            }
        };
        let (mut files, mut folders) = (Vec::new(), Vec::new());
        for e in entries.flatten() {
            if start.elapsed() > LISTING {
                out.truncated = true;
                break;
            }
            let Ok(kind) = e.file_type() else { continue };
            // Un raccourci de dossier (jonction, lien) peut ramener sur ses pas : pas suivi.
            if kind.is_symlink() {
                continue;
            }
            let path = e.path();
            if kind.is_dir() {
                if deep && e.metadata().is_ok_and(|m| attributes(&m) & SYSTEM == 0) {
                    folders.push(path);
                }
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
                if e.metadata().is_ok_and(|m| attributes(&m) & (OFFLINE | RECALL) != 0) {
                    out.online += 1;
                } else {
                    files.push(path);
                }
            }
        }
        let by_name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        files.sort_by_cached_key(by_name);
        folders.sort_by_cached_key(by_name);
        let folder = dir.strip_prefix(root).unwrap_or(&dir).display().to_string();
        for f in files {
            if out.files.len() == MAX_FILES {
                out.truncated = true;
                break;
            }
            let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            out.files.push(FoundFile { path: f.display().to_string(), name, folder: folder.clone() });
        }
        if out.truncated {
            break;
        }
        todo.extend(folders.into_iter().rev());
    }
    Ok(out)
}

struct Worker {
    stdin: ChildStdin,
    answers: mpsc::Receiver<Answer>,
    child: Arc<Mutex<Child>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        end(&self.child);
    }
}

fn end(child: &Mutex<Child>) {
    let mut c = child.lock().unwrap();
    let _ = c.kill();
    let _ = c.wait();
}

/// Processus de recherche. Chaque recherche a un numéro : les demandes d'une recherche arrêtée sont
/// refusées, et ses processus s'arrêtent (ils tiennent un fichier ouvert).
pub struct FolderSearch {
    lib_dir: PathBuf,
    current: AtomicU64,
    workers: [Mutex<Option<Worker>>; WORKERS],
    children: Mutex<Vec<Arc<Mutex<Child>>>>,
    #[cfg(windows)]
    job: Option<crate::engine::job::Job>,
}

impl FolderSearch {
    pub fn new(lib_dir: PathBuf) -> Self {
        FolderSearch {
            lib_dir,
            current: AtomicU64::new(0),
            workers: Default::default(),
            children: Mutex::default(),
            #[cfg(windows)]
            job: crate::engine::job::Job::new(MEMORY),
        }
    }

    /// Arrête la recherche en cours et donne le numéro de la suivante.
    pub fn start(&self) -> u64 {
        let id = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.release();
        id
    }

    /// Arrête cette recherche, si une autre ne l'a pas déjà remplacée.
    pub fn stop(&self, search: u64) {
        if self.current.compare_exchange(search, search + 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            self.release();
        }
    }

    fn release(&self) {
        // D'abord les processus : une demande en cours rend alors la main tout de suite.
        for c in self.children.lock().unwrap().drain(..) {
            end(&c);
        }
        for w in &self.workers {
            *w.lock().unwrap() = None;
        }
    }

    fn spawn(&self) -> std::io::Result<Worker> {
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg("--engine-host").arg(&self.lib_dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Sans fenêtre, et après l'affichage pour le processeur.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        let mut child = cmd.spawn()?;
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.assign(&child);
        }
        let missing = || std::io::Error::other("flux du moteur");
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let mut stdout = BufReader::new(child.stdout.take().ok_or_else(missing)?);
        let (tx, answers) = mpsc::channel();
        std::thread::Builder::new().name("réponses-recherche".into()).spawn(move || {
            while let Ok(Some((answer, _))) = read_frame::<Answer>(&mut stdout) {
                if tx.send(answer).is_err() {
                    break;
                }
            }
        })?;
        let child = Arc::new(Mutex::new(child));
        self.children.lock().unwrap().push(child.clone());
        Ok(Worker { stdin, answers, child })
    }

    /// Envoie une demande au processus `worker` et attend sa réponse. Un processus qui tombe ou ne
    /// répond plus est remplacé à la demande suivante.
    pub fn ask(&self, search: u64, worker: usize, req: Request) -> Result<Value, String> {
        let mut slot = self.workers.get(worker).ok_or("processus inconnu")?.lock().unwrap();
        if self.current.load(Ordering::SeqCst) != search {
            return Err("stopped".into());
        }
        if slot.is_none() {
            *slot = Some(self.spawn().map_err(|e| format!("engine_unavailable: {e}"))?);
            // Arrêtée pendant le lancement : ce processus a pu échapper à `stop`.
            if self.current.load(Ordering::SeqCst) != search {
                *slot = None;
                return Err("stopped".into());
            }
        }
        let w = slot.as_mut().expect("processus lancé");
        let answer = if write_frame(&mut w.stdin, &Envelope { id: 1, req }, &[]).is_ok() { w.answers.recv_timeout(PATIENCE).ok() } else { None };
        match answer {
            Some(Answer::Ok { value, .. }) => Ok(value),
            Some(Answer::Err { error, .. }) => Err(error.as_str().map_or_else(|| error.to_string(), str::to_string)),
            _ => {
                if let Some(w) = slot.take() {
                    self.children.lock().unwrap().retain(|c| !Arc::ptr_eq(c, &w.child));
                }
                Err(if self.current.load(Ordering::SeqCst) == search { "engine_failed" } else { "stopped" }.into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_pdfs_in_order() {
        let root = std::env::temp_dir().join(format!("pdfreader-dossier-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("b\\c")).unwrap();
        std::fs::create_dir_all(root.join("A")).unwrap();
        for f in ["z.pdf", "Élan.PDF", "a.txt", "b\\deux.pdf", "b\\c\\trois.pdf", "A\\un.pdf", "pdf"] {
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let names = |deep| list(&root, deep).unwrap().files.into_iter().map(|f| format!("{}|{}", f.folder, f.name)).collect::<Vec<_>>();
        assert_eq!(names(false), ["|z.pdf", "|Élan.PDF"]);
        assert_eq!(names(true), ["|z.pdf", "|Élan.PDF", "A|un.pdf", "b|deux.pdf", "b\\c|trois.pdf"]);
        assert!(list(&root.join("absent"), true).unwrap_err().starts_with("folder_unreadable"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
