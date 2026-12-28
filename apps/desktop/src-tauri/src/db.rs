//! Base locale SQLite (%APPDATA%\app.pdfreader.desktop\pdfreader.db) : fichiers récents.
//! Schéma : migrations/0001_init.sql .

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use pdfreader_engine::fill::StampLook;
use serde::{Deserialize, Serialize};

pub struct Db(pub Mutex<Connection>);

/// Signature ou initiales mémorisées. Image PNG en data URL ; ne quitte jamais l'appareil.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub kind: String,
    pub method: String,
    pub data: String,
    pub font: Option<String>,
    pub updated_at: i64,
}

/// Tampon personnalisé : son aspect, et son image (PNG en data URL) s'il n'est pas fait de texte.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomStamp {
    /// Vide pour un nouveau tampon.
    pub id: String,
    #[serde(flatten)]
    pub look: StampLook,
    pub image: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentFile {
    pub id: String,
    pub path: String,
    pub name: String,
    pub folder: String,
    pub size_bytes: i64,
    pub page_count: Option<i64>,
    pub starred: bool,
    pub last_opened_at: i64,
    pub exists: bool,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Commentaires dont l'état de lecture est gardé, au plus (les plus récents).
const READS_MAX: i64 = 200_000;

fn comment_key(description: &str) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    Sha256::digest(description.as_bytes())[..16].to_vec()
}

impl Db {
    pub fn open(dir: &Path) -> rusqlite::Result<Self> {
        std::fs::create_dir_all(dir).ok();
        let conn = Connection::open(dir.join("pdfreader.db"))?;
        let version: i64 = conn.query_row("pragma user_version", [], |r| r.get(0))?;
        if version < 1 {
            conn.execute_batch(include_str!("../migrations/0001_init.sql"))?;
            conn.execute_batch("pragma user_version = 1")?;
        }
        if version < 2 {
            conn.execute_batch(concat!("begin;", include_str!("../migrations/0002_stamps.sql"), "pragma user_version = 2; commit;"))?;
        }
        if version < 3 {
            conn.execute_batch(concat!("begin;", include_str!("../migrations/0003_comment_reads.sql"), "pragma user_version = 3; commit;"))?;
            // Mise à jour : les commentaires d'avant ne deviennent pas tous « non lus ».
            conn.execute("insert into comment_reads (key, read, updated_at) values (x'', 1, ?1)", [if version > 0 { now_ms() } else { 0 }])?;
        }
        conn.execute("delete from comment_reads where key in (select key from comment_reads where key <> x'' order by updated_at desc limit -1 offset ?1)", [READS_MAX])?;
        conn.execute_batch("pragma foreign_keys = on")?;
        Ok(Self(Mutex::new(conn)))
    }

    /// Ajoute ou met à jour un fichier récent (retrouvé par son empreinte s'il a été déplacé).
    pub fn touch(&self, fingerprint: &str, path: &str, name: &str, size: u64, pages: i32, thumb: &[u8]) -> rusqlite::Result<()> {
        let c = self.0.lock().unwrap();
        let now = now_ms();
        // Un autre fichier enregistré au même chemin (ancienne version) est remplacé.
        c.execute("delete from recent_files where path = ?1 and fingerprint <> ?2", params![path, fingerprint])?;
        c.execute(
            "insert into recent_files (id, fingerprint, path, name, size_bytes, page_count, thumbnail, last_opened_at, created_at, updated_at)
             values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?8)
             on conflict(fingerprint) do update set path = excluded.path, name = excluded.name,
               size_bytes = excluded.size_bytes, page_count = excluded.page_count,
               thumbnail = excluded.thumbnail, last_opened_at = excluded.last_opened_at, updated_at = excluded.updated_at",
            params![uuid::Uuid::new_v4().to_string(), fingerprint, path, name, size as i64, pages, thumb, now],
        )?;
        Ok(())
    }

    pub fn list(&self, limit: i64) -> rusqlite::Result<Vec<RecentFile>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "select id, path, name, size_bytes, page_count, starred, last_opened_at from recent_files
             order by last_opened_at desc limit ?1",
        )?;
        let rows = st.query_map([limit], |r| {
            let path: String = r.get(1)?;
            let p = Path::new(&path);
            Ok(RecentFile {
                id: r.get(0)?,
                folder: p.parent().map(|d| d.display().to_string()).unwrap_or_default(),
                exists: p.exists(),
                path,
                name: r.get(2)?,
                size_bytes: r.get(3)?,
                page_count: r.get(4)?,
                starred: r.get::<_, i64>(5)? == 1,
                last_opened_at: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    pub fn set_starred(&self, id: &str, starred: bool) -> rusqlite::Result<()> {
        self.0.lock().unwrap().execute("update recent_files set starred = ?2, updated_at = ?3 where id = ?1", params![id, starred as i64, now_ms()])?;
        Ok(())
    }

    pub fn remove(&self, id: &str) -> rusqlite::Result<()> {
        self.0.lock().unwrap().execute("delete from recent_files where id = ?1", [id])?;
        Ok(())
    }

    /// Après un enregistrement, le fichier a une nouvelle empreinte : on la reporte sur le récent
    /// et sur son état de vue, pour ne perdre ni l'un ni l'autre.
    pub fn rekey(&self, old: &str, new: &str, size: u64, thumb: Option<&[u8]>) -> rusqlite::Result<()> {
        if old == new {
            return Ok(());
        }
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute_batch("pragma defer_foreign_keys = on")?;
        tx.execute("delete from view_states where fingerprint = ?1", [new])?;
        tx.execute("delete from recent_files where fingerprint = ?1", [new])?;
        tx.execute(
            "update recent_files set fingerprint = ?2, size_bytes = ?3, thumbnail = coalesce(?4, thumbnail), updated_at = ?5 where fingerprint = ?1",
            params![old, new, size as i64, thumb, now_ms()],
        )?;
        tx.execute("update view_states set fingerprint = ?2 where fingerprint = ?1", [old, new])?;
        tx.commit()
    }

    /// Dernier état de vue d'un document (« restaurer la dernière vue »), au format attendu par
    /// l'interface.
    pub fn view_state(&self, fingerprint: &str) -> Option<serde_json::Value> {
        let c = self.0.lock().unwrap();
        c.query_row(
            "select last_page, zoom_mode, zoom_value, layout, cover_page, rotation, right_panel from view_states where fingerprint = ?1",
            [fingerprint],
            |r| {
                Ok(serde_json::json!({
                    "page": r.get::<_, i64>(0)?,
                    "zoomMode": r.get::<_, String>(1)?,
                    "zoom": r.get::<_, Option<f64>>(2)?,
                    "layout": r.get::<_, String>(3)?,
                    "cover": r.get::<_, i64>(4)? == 1,
                    "rotation": r.get::<_, i64>(5)?,
                    "panel": r.get::<_, Option<String>>(6)?,
                }))
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_view_state(
        &self,
        fingerprint: &str,
        page: i64,
        zoom_mode: &str,
        zoom: Option<f64>,
        layout: &str,
        cover: bool,
        rotation: i64,
        panel: Option<&str>,
    ) -> rusqlite::Result<()> {
        let c = self.0.lock().unwrap();
        // Sans fichier récent correspondant (clé étrangère), rien à mémoriser.
        c.execute(
            "insert into view_states (fingerprint, last_page, zoom_mode, zoom_value, layout, cover_page, rotation, right_panel, updated_at)
             select ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9 where exists (select 1 from recent_files where fingerprint = ?1)
             on conflict(fingerprint) do update set last_page = excluded.last_page, zoom_mode = excluded.zoom_mode,
               zoom_value = excluded.zoom_value, layout = excluded.layout, cover_page = excluded.cover_page,
               rotation = excluded.rotation, right_panel = excluded.right_panel, updated_at = excluded.updated_at",
            params![fingerprint, page.max(1), zoom_mode, zoom, layout, cover as i64, rotation, panel, now_ms()],
        )?;
        Ok(())
    }

    /// Préférences (clé → valeur JSON).
    pub fn preferences(&self) -> rusqlite::Result<serde_json::Map<String, serde_json::Value>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("select key, value from preferences")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = serde_json::Map::new();
        for row in rows {
            let (k, v) = row?;
            if let Ok(v) = serde_json::from_str(&v) {
                out.insert(k, v);
            }
        }
        Ok(out)
    }

    pub fn set_preference(&self, key: &str, value: &serde_json::Value) -> rusqlite::Result<()> {
        self.0.lock().unwrap().execute(
            "insert into preferences (key, value, updated_at) values (?1, ?2, ?3)
             on conflict(key) do update set value = excluded.value, updated_at = excluded.updated_at",
            params![key, value.to_string(), now_ms()],
        )?;
        Ok(())
    }

    pub fn signature(&self, kind: &str) -> rusqlite::Result<Option<Signature>> {
        self.0
            .lock()
            .unwrap()
            .query_row("select kind, method, data, font, updated_at from saved_signatures where kind = ?1", [kind], |r| {
                Ok(Signature { kind: r.get(0)?, method: r.get(1)?, data: r.get(2)?, font: r.get(3)?, updated_at: r.get(4)? })
            })
            .optional()
    }

    pub fn set_signature(&self, kind: &str, method: &str, data: &str, font: Option<&str>) -> rusqlite::Result<()> {
        self.0.lock().unwrap().execute(
            "insert into saved_signatures (kind, method, mime, data, font, updated_at) values (?1, ?2, 'image/png', ?3, ?4, ?5)
             on conflict(kind) do update set method = excluded.method, mime = excluded.mime, data = excluded.data,
               font = excluded.font, updated_at = excluded.updated_at",
            params![kind, method, data, font, now_ms()],
        )?;
        Ok(())
    }

    pub fn delete_signature(&self, kind: &str) -> rusqlite::Result<()> {
        self.0.lock().unwrap().execute("delete from saved_signatures where kind = ?1", [kind])?;
        Ok(())
    }

    /// Tampons personnalisés, du plus ancien au plus récent. Un tampon illisible est ignoré.
    pub fn stamps(&self) -> rusqlite::Result<Vec<CustomStamp>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("select id, look, image from custom_stamps order by created_at, rowid")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().filter_map(|(id, look, image)| Some(CustomStamp { id, look: serde_json::from_str(&look).ok()?, image })).collect())
    }

    /// Ajoute un tampon, ou remplace celui qui porte cet identifiant (sa place ne change pas).
    pub fn set_stamp(&self, s: &CustomStamp) -> rusqlite::Result<()> {
        let look = serde_json::to_string(&s.look).unwrap_or_default();
        self.0.lock().unwrap().execute(
            "insert into custom_stamps (id, look, image, created_at, updated_at) values (?1, ?2, ?3, ?4, ?4)
             on conflict(id) do update set look = excluded.look, image = excluded.image, updated_at = excluded.updated_at",
            params![s.id, look, s.image, now_ms()],
        )?;
        Ok(())
    }

    pub fn delete_stamp(&self, id: &str) -> rusqlite::Result<()> {
        self.0.lock().unwrap().execute("delete from custom_stamps where id = ?1", [id])?;
        Ok(())
    }

    /// Date depuis laquelle les nouveautés comptent, et état de chaque commentaire (`None` : jamais vu).
    pub fn comment_reads(&self, comments: &[String]) -> rusqlite::Result<(i64, Vec<Option<bool>>)> {
        let c = self.0.lock().unwrap();
        let since = c.query_row("select updated_at from comment_reads where key = x''", [], |r| r.get(0)).optional()?.unwrap_or(0);
        let mut st = c.prepare("select read from comment_reads where key = ?1")?;
        let read = comments.iter().map(|k| st.query_row([comment_key(k)], |r| r.get(0)).optional()).collect::<rusqlite::Result<_>>()?;
        Ok((since, read))
    }

    pub fn set_comment_reads(&self, comments: &[String], read: bool) -> rusqlite::Result<()> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare("insert into comment_reads (key, read, updated_at) values (?1, ?2, ?3) on conflict(key) do update set read = excluded.read, updated_at = excluded.updated_at")?;
            for k in comments {
                st.execute(params![comment_key(k), read, now_ms()])?;
            }
        }
        tx.commit()
    }

    pub fn reset_preferences(&self) -> rusqlite::Result<()> {
        self.0.lock().unwrap().execute("delete from preferences", [])?;
        Ok(())
    }

    /// Enregistre une copie de récupération ; renvoie les fichiers des copies précédentes du même
    /// document, à supprimer.
    pub fn add_snapshot(&self, fingerprint: &str, original: &str, snapshot: &str) -> rusqlite::Result<Vec<String>> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        let old = {
            let mut st = tx.prepare("select snapshot_path from recovery_snapshots where original_path = ?1")?;
            let rows = st.query_map([original], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.execute("delete from recovery_snapshots where original_path = ?1", [original])?;
        tx.execute(
            "insert into recovery_snapshots (id, fingerprint, original_path, snapshot_path, created_at) values (?1, ?2, ?3, ?4, ?5)",
            params![uuid::Uuid::new_v4().to_string(), fingerprint, original, snapshot, now_ms()],
        )?;
        tx.commit()?;
        Ok(old)
    }

    /// (id, chemin d'origine, fichier de la copie, date)
    pub fn snapshots(&self) -> rusqlite::Result<Vec<(String, String, String, i64)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("select id, coalesce(original_path, ''), snapshot_path, created_at from recovery_snapshots order by created_at desc")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        rows.collect()
    }

    /// Oublie les copies d'un document (par identifiant ou par chemin d'origine) ; renvoie leurs
    /// fichiers, à supprimer.
    pub fn remove_snapshots(&self, id: Option<&str>, original: Option<&str>) -> rusqlite::Result<Vec<String>> {
        let c = self.0.lock().unwrap();
        let files = {
            let mut st = c.prepare("select snapshot_path from recovery_snapshots where id = ?1 or original_path = ?2")?;
            let rows = st.query_map(params![id, original], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        c.execute("delete from recovery_snapshots where id = ?1 or original_path = ?2", params![id, original])?;
        Ok(files)
    }

    pub fn thumbnail(&self, id: &str) -> Option<Vec<u8>> {
        self.0
            .lock()
            .unwrap()
            .query_row("select thumbnail from recent_files where id = ?1", [id], |r| r.get::<_, Option<Vec<u8>>>(0))
            .optional()
            .ok()
            .flatten()
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une base d'avant les tampons personnalisés est mise à niveau sans rien perdre.
    #[test]
    fn upgrade_keeps_data() {
        let dir = std::env::temp_dir().join(format!("pdfreader-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        {
            let c = Connection::open(dir.join("pdfreader.db")).unwrap();
            c.execute_batch(include_str!("../migrations/0001_init.sql")).unwrap();
            c.execute_batch("pragma user_version = 1; insert into preferences (key, value, updated_at) values ('uiScale', '125', 1)").unwrap();
        }
        let look = |text: &str| StampLook { text: text.into(), details: "{nom}\n{date}".into(), color: [190, 30, 45], size: 18.0, frame: true };
        let db = Db::open(&dir).unwrap();
        assert_eq!(db.preferences().unwrap()["uiScale"], 125);
        assert!(db.stamps().unwrap().is_empty());
        // Mise à jour : seuls les commentaires écrits à partir de maintenant compteront.
        let keys = ["a".to_string(), "b".to_string()];
        let (since, read) = db.comment_reads(&keys).unwrap();
        assert!(since > 0 && read == [None, None]);
        db.set_comment_reads(&keys, true).unwrap();
        db.set_comment_reads(&keys[1..], false).unwrap();
        db.set_stamp(&CustomStamp { id: "a".into(), look: look("Reçu"), image: None }).unwrap();
        db.set_stamp(&CustomStamp { id: "b".into(), look: look("Logo"), image: Some("data:image/png;base64,AAAA".into()) }).unwrap();
        db.set_stamp(&CustomStamp { id: "a".into(), look: look("Vu"), image: None }).unwrap();
        drop(db);
        // Rouverte : la mise à niveau ne se refait pas, l'ordre et les modifications sont gardés.
        let db = Db::open(&dir).unwrap();
        let list = db.stamps().unwrap();
        assert_eq!(list.iter().map(|s| (s.id.as_str(), s.look.text.as_str(), s.image.is_some())).collect::<Vec<_>>(), [("a", "Vu", false), ("b", "Logo", true)]);
        assert_eq!(list[0].look.details, "{nom}\n{date}");
        assert_eq!(db.comment_reads(&keys).unwrap(), (since, vec![Some(true), Some(false)]));
        db.delete_stamp("a").unwrap();
        assert_eq!(db.stamps().unwrap().len(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
        // Première installation : tout commentaire jamais vu est nouveau.
        assert_eq!(Db::open(&dir).unwrap().comment_reads(&keys).unwrap(), (0, vec![None, None]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
