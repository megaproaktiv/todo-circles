//! Local SQLite database, daily backups (keep the newest 5), export and import.

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::model::{Scope, Settings, Task};

pub const BACKUPS_TO_KEEP: usize = 5;

pub struct Db {
    conn: Connection,
    /// Folder for backups; `None` for a temporary in-memory database.
    backup_dir: Option<PathBuf>,
    pub path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
pub struct ExportFile {
    pub app: String,
    pub version: u32,
    pub exported_at: String,
    pub settings: Settings,
    pub tasks: Vec<Task>,
    /// Time tracking (minutes per task and day).
    #[serde(default)]
    pub track: Vec<TrackRow>,
}

/// Minutes a task was today's main task on one day ("YYYY-MM-DD").
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackRow {
    pub task_id: i64,
    pub day: String,
    pub minutes: i64,
}

fn read_track(conn: &Connection) -> rusqlite::Result<Vec<TrackRow>> {
    let mut stmt = conn.prepare("SELECT task_id, day, minutes FROM track ORDER BY day, task_id")?;
    let rows = stmt.query_map([], |r| Ok(TrackRow { task_id: r.get(0)?, day: r.get(1)?, minutes: r.get(2)? }))?;
    rows.collect()
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tasks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL DEFAULT '',
            abstract TEXT NOT NULL DEFAULT '',
            detail TEXT NOT NULL DEFAULT '',
            scope INTEGER NOT NULL DEFAULT 0,
            importance INTEGER NOT NULL DEFAULT 1,
            urgency INTEGER NOT NULL DEFAULT 2,
            created INTEGER NOT NULL,
            scope_since INTEGER NOT NULL,
            done INTEGER NOT NULL DEFAULT 0,
            done_at INTEGER,
            due INTEGER,
            mark INTEGER,
            progress INTEGER NOT NULL DEFAULT 0,
            size INTEGER NOT NULL DEFAULT 0,
            pinned INTEGER NOT NULL DEFAULT 0,
            link INTEGER,
            resources TEXT,
            parent INTEGER,
            done_note TEXT NOT NULL DEFAULT '',
            done_mails TEXT,
            level INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS track (
            task_id INTEGER NOT NULL,
            day TEXT NOT NULL,
            minutes INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (task_id, day)
        );",
    )?;
    migrate(conn)
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!("PRAGMA table_info({table})"))
        .and_then(|mut st| {
            let names: rusqlite::Result<Vec<String>> = st.query_map([], |r| r.get::<_, String>(1))?.collect();
            names
        })
        .map(|names| names.iter().any(|n| n == column))
        .unwrap_or(false)
}

/// Databases from older versions get the new columns.
fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "tasks", "due") {
        conn.execute("ALTER TABLE tasks ADD COLUMN due INTEGER", [])?;
    }
    if !has_column(conn, "tasks", "mark") {
        conn.execute("ALTER TABLE tasks ADD COLUMN mark INTEGER", [])?;
    }
    if !has_column(conn, "tasks", "progress") {
        conn.execute("ALTER TABLE tasks ADD COLUMN progress INTEGER NOT NULL DEFAULT 0", [])?;
    }
    if !has_column(conn, "tasks", "size") {
        conn.execute("ALTER TABLE tasks ADD COLUMN size INTEGER NOT NULL DEFAULT 0", [])?;
    }
    if !has_column(conn, "tasks", "pinned") {
        conn.execute("ALTER TABLE tasks ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0", [])?;
    }
    if !has_column(conn, "tasks", "link") {
        conn.execute("ALTER TABLE tasks ADD COLUMN link INTEGER", [])?;
    }
    if !has_column(conn, "tasks", "resources") {
        conn.execute("ALTER TABLE tasks ADD COLUMN resources TEXT", [])?;
    }
    if !has_column(conn, "tasks", "parent") {
        conn.execute("ALTER TABLE tasks ADD COLUMN parent INTEGER", [])?;
    }
    if !has_column(conn, "tasks", "done_note") {
        conn.execute("ALTER TABLE tasks ADD COLUMN done_note TEXT NOT NULL DEFAULT ''", [])?;
    }
    if !has_column(conn, "tasks", "done_mails") {
        conn.execute("ALTER TABLE tasks ADD COLUMN done_mails TEXT", [])?;
    }
    if !has_column(conn, "tasks", "level") {
        conn.execute("ALTER TABLE tasks ADD COLUMN level INTEGER NOT NULL DEFAULT 0", [])?;
    }
    Ok(())
}

fn read_tasks(conn: &Connection) -> rusqlite::Result<Vec<Task>> {
    // Older files (e.g. imported backups) may not have the due column yet.
    let due = if has_column(conn, "tasks", "due") { "due" } else { "NULL" };
    let mark = if has_column(conn, "tasks", "mark") { "mark" } else { "NULL" };
    let progress = if has_column(conn, "tasks", "progress") { "progress" } else { "0" };
    let size = if has_column(conn, "tasks", "size") { "size" } else { "0" };
    let pinned = if has_column(conn, "tasks", "pinned") { "pinned" } else { "0" };
    let link = if has_column(conn, "tasks", "link") { "link" } else { "NULL" };
    let resources = if has_column(conn, "tasks", "resources") { "resources" } else { "NULL" };
    let parent = if has_column(conn, "tasks", "parent") { "parent" } else { "NULL" };
    let done_note = if has_column(conn, "tasks", "done_note") { "done_note" } else { "''" };
    let done_mails = if has_column(conn, "tasks", "done_mails") { "done_mails" } else { "NULL" };
    let level = if has_column(conn, "tasks", "level") { "level" } else { "0" };
    let mut stmt = conn.prepare(&format!(
        "SELECT id, title, abstract, detail, scope, importance, urgency, created, scope_since, done, done_at, {due}, {mark}, {progress}, {size}, {pinned}, {link}, {resources}, {parent}, {done_note}, {done_mails}, {level}
         FROM tasks ORDER BY id"
    ))?;
    let rows = stmt.query_map([], |r| {
        Ok(Task {
            id: r.get(0)?,
            title: r.get(1)?,
            summary: r.get(2)?,
            detail: r.get(3)?,
            scope: Scope::from_i64(r.get(4)?),
            importance: r.get::<_, i64>(5)?.clamp(0, 2) as u8,
            urgency: r.get::<_, i64>(6)?.clamp(0, 3) as u8,
            created: r.get(7)?,
            scope_since: r.get(8)?,
            done: r.get::<_, i64>(9)? != 0,
            done_at: r.get(10)?,
            due: r.get(11)?,
            mark: crate::model::mark_from_i64(r.get(12)?),
            progress: r.get::<_, i64>(13)?.clamp(0, 8) as u8,
            size: r.get::<_, i64>(14)?.clamp(0, 4) as u8,
            pinned: r.get::<_, i64>(15)? != 0,
            link: r.get::<_, Option<i64>>(16)?.map(Scope::from_i64),
            resources: res_from_sql(r.get(17)?),
            parent: r.get(18)?,
            done_note: r.get::<_, Option<String>>(19)?.unwrap_or_default(),
            done_mails: res_from_sql(r.get(20)?),
            level: r.get::<_, i64>(21)?.clamp(0, (crate::model::MAX_LEVELS - 1) as i64) as u8,
        })
    })?;
    rows.collect()
}

/// Links are stored as JSON text (NULL when there are none).
fn res_to_sql(r: &[crate::model::Resource]) -> Option<String> {
    if r.is_empty() {
        None
    } else {
        serde_json::to_string(r).ok()
    }
}

fn res_from_sql(v: Option<String>) -> Vec<crate::model::Resource> {
    v.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn read_settings(conn: &Connection) -> Option<Settings> {
    conn.query_row("SELECT value FROM settings WHERE key = 'growth'", [], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|s| serde_json::from_str(&s).ok())
}

impl Db {
    pub fn data_dir() -> PathBuf {
        if let Ok(p) = std::env::var("CIRCLE_TODO_DIR") {
            return PathBuf::from(p);
        }
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("CircleToDo")
    }

    /// Folder used before the app was renamed (Kreis-ToDo).
    fn old_data_dir() -> Option<PathBuf> {
        if std::env::var("CIRCLE_TODO_DIR").is_ok() {
            return None;
        }
        dirs::data_dir().map(|d| d.join("KreisToDo"))
    }

    /// First start after the rename: copy the tasks and backups from the old
    /// folder. The old folder is left untouched.
    fn adopt_old_data(dir: &Path) {
        let Some(old) = Self::old_data_dir() else { return };
        let old_db = old.join("todos.db");
        if dir.join("todos.db").exists() || !old_db.exists() {
            return;
        }
        let _ = std::fs::copy(&old_db, dir.join("todos.db"));
        let (old_b, new_b) = (old.join("Sicherungen"), dir.join("Sicherungen"));
        if let Ok(entries) = std::fs::read_dir(&old_b) {
            let _ = std::fs::create_dir_all(&new_b);
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().map(|x| x == "db").unwrap_or(false) {
                    if let Some(name) = p.file_name() {
                        let _ = std::fs::copy(&p, new_b.join(name));
                    }
                }
            }
        }
    }

    pub fn open_default() -> Result<Db, String> {
        let dir = Self::data_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Self::adopt_old_data(&dir);
        let path = dir.join("todos.db");
        let conn = Connection::open(&path).map_err(|e| e.to_string())?;
        init_schema(&conn).map_err(|e| e.to_string())?;
        Ok(Db {
            conn,
            backup_dir: Some(dir.join("Sicherungen")),
            path: Some(path),
        })
    }

    pub fn open_memory() -> Db {
        let conn = Connection::open_in_memory().expect("in-memory database");
        init_schema(&conn).expect("schema");
        Db {
            conn,
            backup_dir: None,
            path: None,
        }
    }

    pub fn backup_dir(&self) -> Option<&Path> {
        self.backup_dir.as_deref()
    }

    pub fn load_tasks(&self) -> Vec<Task> {
        read_tasks(&self.conn).unwrap_or_default()
    }

    pub fn load_settings(&self) -> Settings {
        read_settings(&self.conn).unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) {
        if let Ok(json) = serde_json::to_string(s) {
            let _ = self.conn.execute(
                "INSERT INTO settings (key, value) VALUES ('growth', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![json],
            );
        }
    }

    pub fn insert(&self, t: &Task) -> i64 {
        let _ = self.conn.execute(
            "INSERT INTO tasks (title, abstract, detail, scope, importance, urgency, created, scope_since, done, done_at, due, mark, progress, size, pinned, link, resources, parent, done_note, done_mails, level)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            params![
                t.title,
                t.summary,
                t.detail,
                t.scope.to_i64(),
                t.importance as i64,
                t.urgency as i64,
                t.created,
                t.scope_since,
                t.done as i64,
                t.done_at,
                t.due,
                crate::model::mark_to_i64(t.mark),
                t.progress as i64,
                t.size as i64,
                t.pinned as i64,
                t.link.map(|s| s.to_i64()),
                res_to_sql(&t.resources),
                t.parent,
                t.done_note,
                res_to_sql(&t.done_mails),
                t.level as i64
            ],
        );
        self.conn.last_insert_rowid()
    }

    pub fn update(&self, t: &Task) {
        let _ = self.conn.execute(
            "UPDATE tasks SET title = ?2, abstract = ?3, detail = ?4, scope = ?5, importance = ?6,
                 urgency = ?7, created = ?8, scope_since = ?9, done = ?10, done_at = ?11, due = ?12, mark = ?13, progress = ?14, size = ?15, pinned = ?16, link = ?17, resources = ?18, parent = ?19, done_note = ?20, done_mails = ?21, level = ?22
             WHERE id = ?1",
            params![
                t.id,
                t.title,
                t.summary,
                t.detail,
                t.scope.to_i64(),
                t.importance as i64,
                t.urgency as i64,
                t.created,
                t.scope_since,
                t.done as i64,
                t.done_at,
                t.due,
                crate::model::mark_to_i64(t.mark),
                t.progress as i64,
                t.size as i64,
                t.pinned as i64,
                t.link.map(|s| s.to_i64()),
                res_to_sql(&t.resources),
                t.parent,
                t.done_note,
                res_to_sql(&t.done_mails),
                t.level as i64
            ],
        );
    }

    pub fn delete(&self, id: i64) {
        let _ = self.conn.execute("DELETE FROM tasks WHERE id = ?1", params![id]);
    }

    /// Replace every task with the given list (keeps ids). Used by undo and import.
    pub fn replace_all(&mut self, tasks: &[Task]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM tasks", []).map_err(|e| e.to_string())?;
        for t in tasks {
            tx.execute(
                "INSERT INTO tasks (id, title, abstract, detail, scope, importance, urgency, created, scope_since, done, done_at, due, mark, progress, size, pinned, link, resources, parent, done_note, done_mails, level)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
                params![
                    t.id,
                    t.title,
                    t.summary,
                    t.detail,
                    t.scope.to_i64(),
                    t.importance as i64,
                    t.urgency as i64,
                    t.created,
                    t.scope_since,
                    t.done as i64,
                    t.done_at,
                t.due,
                crate::model::mark_to_i64(t.mark),
                t.progress as i64,
                t.size as i64,
                t.pinned as i64,
                t.link.map(|s| s.to_i64()),
                res_to_sql(&t.resources),
                t.parent,
                t.done_note,
                res_to_sql(&t.done_mails),
                t.level as i64
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    fn vacuum_into(&self, target: &Path) -> Result<(), String> {
        if target.exists() {
            std::fs::remove_file(target).map_err(|e| e.to_string())?;
        }
        self.conn
            .execute("VACUUM INTO ?1", params![target.to_string_lossy().to_string()])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Make today's backup if it doesn't exist yet. Returns Some(file name) when one was made.
    pub fn daily_backup(&self, force: bool) -> Result<Option<String>, String> {
        let Some(dir) = &self.backup_dir else {
            return Ok(None);
        };
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let name = format!("todos-{}.db", chrono::Local::now().format("%Y-%m-%d"));
        let target = dir.join(&name);
        if target.exists() && !force {
            return Ok(None);
        }
        self.vacuum_into(&target)?;
        // Keep only the newest backups.
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("todos-") && n.ends_with(".db"))
                    .unwrap_or(false)
            })
            .collect();
        files.sort();
        while files.len() > BACKUPS_TO_KEEP {
            let old = files.remove(0);
            let _ = std::fs::remove_file(old);
        }
        Ok(Some(name))
    }

    /// Is the data (tasks and time tracking) the same as in the newest daily backup?
    /// Ok(None): no backup yet (or picture mode); Ok(Some((file, unchanged))).
    pub fn backup_state(&self) -> Result<Option<(String, bool)>, String> {
        let Some(newest) = self
            .list_backups()
            .into_iter()
            .find(|p| p.file_name().and_then(|n| n.to_str()).map(|n| n.starts_with("todos-")).unwrap_or(false))
        else {
            return Ok(None);
        };
        let name = newest.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        let (tasks, _, track) = import_file(&newest)?;
        let same_tasks = serde_json::to_value(&tasks).ok() == serde_json::to_value(self.load_tasks()).ok();
        let same_track =
            serde_json::to_value(track.unwrap_or_default()).ok() == serde_json::to_value(self.load_track()).ok();
        Ok(Some((name, same_tasks && same_track)))
    }

    /// A copy of the whole database outside the rotating backups (folder "Archiv").
    pub fn archive_copy(&self) -> Result<PathBuf, String> {
        let Some(dir) = self.backup_dir.as_ref().and_then(|b| b.parent()).map(|d| d.join("Archiv")) else {
            return Err(crate::i18n::t("Keine Datenbank-Datei (Bildmodus).", "No database file (picture mode).").to_string());
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let target = dir.join(format!("todos-bis-{}.db", chrono::Local::now().format("%Y-%m-%d-%H%M%S")));
        self.vacuum_into(&target)?;
        Ok(target)
    }

    pub fn list_backups(&self) -> Vec<PathBuf> {
        let Some(dir) = &self.backup_dir else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().map(|e| e == "db").unwrap_or(false))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files.reverse();
        files
    }

    pub fn load_track(&self) -> Vec<TrackRow> {
        read_track(&self.conn).unwrap_or_default()
    }

    /// Add minutes for a task on a day.
    pub fn add_track(&self, task_id: i64, day: &str, minutes: i64) {
        let _ = self.conn.execute(
            "INSERT INTO track (task_id, day, minutes) VALUES (?1, ?2, ?3)
             ON CONFLICT(task_id, day) DO UPDATE SET minutes = minutes + excluded.minutes",
            params![task_id, day, minutes],
        );
    }

    /// Replace all tracking rows (import).
    pub fn replace_track(&mut self, rows: &[TrackRow]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM track", []).map_err(|e| e.to_string())?;
        for r in rows {
            tx.execute(
                "INSERT OR REPLACE INTO track (task_id, day, minutes) VALUES (?1, ?2, ?3)",
                params![r.task_id, r.day, r.minutes],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn export_json(&self, path: &Path, tasks: &[Task], settings: &Settings) -> Result<(), String> {
        let file = ExportFile {
            app: "Circle-ToDo".into(),
            version: 1,
            exported_at: chrono::Local::now().to_rfc3339(),
            settings: settings.clone(),
            tasks: tasks.to_vec(),
            track: self.load_track(),
        };
        let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }

    pub fn export_db(&self, path: &Path) -> Result<(), String> {
        self.vacuum_into(path)
    }
}

/// Read tasks (and settings, if present) from an exported JSON file or a database file.
pub fn import_file(path: &Path) -> Result<(Vec<Task>, Option<Settings>, Option<Vec<TrackRow>>), String> {
    let is_json = path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if is_json {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let file: ExportFile =
            serde_json::from_str(&text).map_err(|e| crate::tf!("Datei nicht lesbar: {e}", "File not readable: {e}"))?;
        Ok((file.tasks, Some(file.settings), Some(file.track)))
    } else {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| e.to_string())?;
        let tasks = read_tasks(&conn).map_err(|e| crate::tf!("Keine Circle-ToDo-Datenbank: {e}", "Not a Circle-ToDo database: {e}"))?;
        Ok((tasks, read_settings(&conn), read_track(&conn).ok()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_backup_export_import() {
        let dir = std::env::temp_dir().join(format!("circle-todo-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("CIRCLE_TODO_DIR", &dir);
        let mut db = Db::open_default().unwrap();
        let mut t = Task::new(Scope::Weekly);
        t.title = "Test".into();
        t.mark = Some([150, 90, 220]);
        t.progress = 3;
        t.size = 2;
        t.pinned = true;
        t.link = Some(Scope::Daily);
        t.id = db.insert(&t);
        assert_eq!(db.load_tasks().len(), 1);
        assert_eq!(db.load_tasks()[0].mark, Some([150, 90, 220]));
        assert_eq!(db.load_tasks()[0].progress, 3);
        assert_eq!(db.load_tasks()[0].size, 2);
        assert!(db.load_tasks()[0].pinned);
        assert_eq!(db.load_tasks()[0].link, Some(Scope::Daily));
        t.title = "Geändert".into();
        db.update(&t);
        assert_eq!(db.load_tasks()[0].title, "Geändert");

        // Backups: today's is made once; old ones beyond 5 are removed.
        let bdir = db.backup_dir().unwrap().to_path_buf();
        std::fs::create_dir_all(&bdir).unwrap();
        for d in 1..=7 {
            std::fs::write(bdir.join(format!("todos-2020-01-0{d}.db")), b"x").unwrap();
        }
        assert!(db.daily_backup(false).unwrap().is_some());
        assert!(db.daily_backup(false).unwrap().is_none());
        assert_eq!(db.list_backups().len(), BACKUPS_TO_KEEP);

        // Import from today's backup and from JSON export.
        let newest = db.list_backups()[0].clone();
        let (tasks, _, _) = import_file(&newest).unwrap();
        assert_eq!(tasks.len(), 1);
        let json = dir.join("export.json");
        db.export_json(&json, &db.load_tasks(), &Settings::default()).unwrap();
        db.add_track(t.id, "2026-11-30", 5);
        db.add_track(t.id, "2026-11-30", 10);
        assert_eq!(db.load_track()[0].minutes, 15);
        db.export_json(&json, &db.load_tasks(), &Settings::default()).unwrap();
        let (tasks, s, track) = import_file(&json).unwrap();
        assert_eq!(track.unwrap()[0].minutes, 15);
        assert_eq!(tasks[0].title, "Geändert");
        assert!(s.is_some());

        db.delete(t.id);
        assert!(db.load_tasks().is_empty());
        db.replace_all(&tasks).unwrap();
        assert_eq!(db.load_tasks()[0].id, t.id);

        // Levels are stored; "Neue Datenbank" needs a backup with nothing changed since.
        let mut p = db.load_tasks()[0].clone();
        p.level = 1;
        db.update(&p);
        assert_eq!(db.load_tasks()[0].level, 1);
        assert!(!db.backup_state().unwrap().unwrap().1, "changed since the backup");
        db.daily_backup(true).unwrap();
        assert!(db.backup_state().unwrap().unwrap().1, "same as the backup");
        db.add_track(p.id, "2026-12-01", 3);
        assert!(!db.backup_state().unwrap().unwrap().1, "tracking counts as a change");
        db.daily_backup(true).unwrap();
        let archive = db.archive_copy().unwrap();
        assert!(archive.exists());
        let (archived, _, _) = import_file(&archive).unwrap();
        assert_eq!(archived[0].level, 1);
        db.replace_all(&[]).unwrap();
        assert!(db.load_tasks().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completion_note_and_date() {
        let mut db = Db::open_memory();
        let mut t = Task::new(Scope::Daily);
        t.title = "Notiz".into();
        t.id = db.insert(&t);
        assert_eq!(db.load_tasks()[0].done_note, "");
        t.done = true;
        t.done_at = Some(1_765_000_000);
        t.done_note = "Angebot verschickt, Ablage im Ordner".into();
        db.update(&t);
        let back = &db.load_tasks()[0];
        assert!(back.done);
        assert_eq!(back.done_at, Some(1_765_000_000));
        assert_eq!(back.done_note, "Angebot verschickt, Ablage im Ordner");
        db.replace_all(&[back.clone()]).unwrap();
        assert_eq!(db.load_tasks()[0].done_note, "Angebot verschickt, Ablage im Ordner");
        // JSON without the field (older export) still reads.
        let json = serde_json::to_string(back).unwrap().replace(",\"done_note\":\"Angebot verschickt, Ablage im Ordner\"", "");
        assert!(!json.contains("done_note"));
        let old: Task = serde_json::from_str(&json).unwrap();
        assert_eq!(old.done_note, "");
        assert!(old.done_mails.is_empty());
        // Mails on the completion are stored with the task.
        let mut m = back.clone();
        m.done_mails.push(crate::model::Resource {
            kind: crate::model::ResKind::Mail,
            target: String::new(),
            title: "Auftrag bestätigt".into(),
            added: 1,
            mail: Some(crate::model::MailCopy { subject: "Auftrag bestätigt".into(), body: "Danke".into(), ..Default::default() }),
            event: None,
        });
        db.update(&m);
        let got = &db.load_tasks()[0];
        assert_eq!(got.done_mails.len(), 1);
        assert_eq!(got.done_mails[0].mail.as_ref().unwrap().body, "Danke");
        assert!(got.resources.is_empty());
    }

    #[test]
    fn old_database_gets_note_column() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL DEFAULT '', abstract TEXT NOT NULL DEFAULT '',
             detail TEXT NOT NULL DEFAULT '', scope INTEGER NOT NULL DEFAULT 0, importance INTEGER NOT NULL DEFAULT 1,
             urgency INTEGER NOT NULL DEFAULT 2, created INTEGER NOT NULL, scope_since INTEGER NOT NULL,
             done INTEGER NOT NULL DEFAULT 0, done_at INTEGER);
             INSERT INTO tasks (title, created, scope_since) VALUES ('Alt', 1, 1);",
        )
        .unwrap();
        assert_eq!(read_tasks(&conn).unwrap()[0].done_note, "");
        init_schema(&conn).unwrap();
        assert!(has_column(&conn, "tasks", "done_note"));
        assert!(has_column(&conn, "tasks", "done_mails"));
        assert_eq!(read_tasks(&conn).unwrap()[0].title, "Alt");
    }
}
