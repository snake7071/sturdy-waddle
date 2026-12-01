// GNU General Public License v3.0
// Long-Term Tiered Memory Store (SQLite via rusqlite) & App Index Cache

use crate::hands::indexer::InstalledApp;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: Option<i64>,
    pub key: String,
    pub category: String, // "preference", "fact", "project", "summary"
    pub content: String,
    pub tags: Vec<String>,
    pub updated_at: u64,
}

pub struct MemoryStore {
    conn: Mutex<Connection>,
}

/// Categories that may be written through `save` (the assistant and the Dashboard).
/// `system` rows are internal and written directly by the store.
pub const USER_CATEGORIES: &[&str] = &["preference", "profile", "fact", "project", "summary"];
const MAX_KEY_CHARS: usize = 64;
const MAX_CONTENT_CHARS: usize = 500;
const MAX_SUMMARY_CHARS: usize = 2000;
/// Conversation summaries kept in the database (older ones are deleted on save).
const MAX_SUMMARIES: usize = 30;
const MAX_PREFERENCES_IN_PROMPT: usize = 20;
const MAX_FACTS_IN_PROMPT: usize = 8;
const MAX_SUMMARIES_IN_PROMPT: usize = 2;

const STOP_WORDS: &[&str] = &[
    "это", "как", "что", "где", "когда", "почему", "зачем", "мне", "меня", "для", "или", "так",
    "там", "тут", "вот", "уже", "еще", "ещё", "все", "всё", "его", "она", "они", "оно", "ты",
    "мой", "моя", "мои", "твой", "можешь", "можно", "нужно", "надо", "есть", "был", "была",
    "подскажи", "пожалуйста", "скажи", "сделай", "давай", "хочу",
    "how", "what", "the", "and", "for", "with", "from", "this", "that", "you", "your", "can",
    "please", "are", "was", "is", "it", "my", "me",
];

/// Lowercased (Unicode) query words reduced to a prefix stem, deduplicated.
fn query_stems(query: &str) -> Vec<String> {
    let mut stems: Vec<String> = Vec::new();
    for word in query.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        let len = word.chars().count();
        if len < 3 || STOP_WORDS.contains(&word) {
            continue;
        }
        let stem = stem_word(word);
        if !stems.contains(&stem) {
            stems.push(stem);
        }
        if stems.len() >= 12 {
            break;
        }
    }
    stems
}

/// Very light stemming: words longer than 5 characters lose up to 2 trailing characters
/// (Russian case endings, English plurals/suffixes), never going below 4 characters.
fn stem_word(word: &str) -> String {
    let chars: Vec<char> = word.chars().collect();
    let keep = if chars.len() > 5 { (chars.len() - 2).max(4) } else { chars.len() };
    chars[..keep].iter().collect()
}

/// Number of distinct query stems found in the memory; key/tag hits count double.
fn match_score(stems: &[String], key: &str, content: &str, tags: &str) -> usize {
    let key = key.to_lowercase().replace('_', " ");
    let content = content.to_lowercase();
    let tags = tags.to_lowercase();
    stems
        .iter()
        .map(|s| {
            if key.contains(s.as_str()) || tags.contains(s.as_str()) {
                2
            } else if content.contains(s.as_str()) {
                1
            } else {
                0
            }
        })
        .sum()
}

impl MemoryStore {
    pub fn new(db_path: &str) -> Result<Self, rusqlite::Error> {
        let conn = Connection::open(db_path)?;

        // 1. Memories Table (Unified Master Store)
        conn.execute(
            "CREATE TABLE IF NOT EXISTS memories (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                key TEXT UNIQUE NOT NULL,
                category TEXT NOT NULL,
                content TEXT NOT NULL,
                tags TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );",
            [],
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_memories_category ON memories(category);",
            [],
        )?;

        // Legacy "shadow" tables (user_profile / facts / project_notes) only ever held copies of
        // rows in `memories` and were never read. Drop them so they stop drifting out of sync.
        conn.execute_batch(
            "DROP TABLE IF EXISTS user_profile;
             DROP TABLE IF EXISTS facts;
             DROP TABLE IF EXISTS project_notes;",
        )?;

        // 5. Installed Desktop Applications Table (XDG / OS Index)
        conn.execute(
            "CREATE TABLE IF NOT EXISTS installed_apps (
                id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                exec_cmd TEXT NOT NULL,
                keywords TEXT,
                icon TEXT,
                desktop_file_path TEXT
            );",
            [],
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_apps_name ON installed_apps(display_name);",
            [],
        )?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Saves (or updates by key) a memory written by the assistant or the Dashboard.
    /// Category, key and content are validated: memory is injected into every prompt, so
    /// unbounded or arbitrary-category writes would be a prompt-injection and growth risk.
    pub fn save(&self, item: MemoryItem) -> Result<(), String> {
        let category = item.category.trim().to_lowercase();
        if !USER_CATEGORIES.contains(&category.as_str()) {
            return Err(format!(
                "Unknown memory category '{}'. Allowed: {}",
                item.category,
                USER_CATEGORIES.join(", ")
            ));
        }
        let key: String = item.key.trim().chars().take(MAX_KEY_CHARS).collect();
        if key.is_empty() {
            return Err("Memory key must not be empty".into());
        }
        if key.starts_with("sys_") {
            return Err("Keys starting with 'sys_' are reserved".into());
        }
        let content = item.content.trim();
        if content.is_empty() {
            return Err("Memory content must not be empty".into());
        }
        let max_chars = if category == "summary" { MAX_SUMMARY_CHARS } else { MAX_CONTENT_CHARS };
        let content: String = content.chars().take(max_chars).collect();
        let tags: Vec<String> = item
            .tags
            .iter()
            .map(|t| t.trim().chars().take(32).collect::<String>())
            .filter(|t| !t.is_empty())
            .take(8)
            .collect();
        let tags_json = serde_json::to_string(&tags).unwrap_or_else(|_| "[]".into());

        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        conn.execute(
            "INSERT INTO memories (key, category, content, tags, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key) DO UPDATE SET
                category = excluded.category,
                content = excluded.content,
                tags = excluded.tags,
                updated_at = excluded.updated_at;",
            params![key, category, content, tags_json, now],
        )
        .map_err(|e| format!("Database error saving memory: {}", e))?;

        if category == "summary" {
            Self::purge_summaries_locked(&conn, MAX_SUMMARIES)?;
        }
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM memories WHERE id = ?1;", params![id])
            .map_err(|e| format!("Error deleting memory: {}", e))?;
        Ok(())
    }

    pub fn delete_by_key(&self, key: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM memories WHERE key = ?1;", params![key])
            .map_err(|e| format!("Error deleting memory: {}", e))?;
        Ok(())
    }

    pub fn get_all(&self) -> Result<Vec<MemoryItem>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, key, category, content, tags, updated_at FROM memories WHERE category != 'system' ORDER BY updated_at DESC")
            .map_err(|e| e.to_string())?;

        let items = stmt
            .query_map([], |row| {
                let tags_str: String = row.get(4)?;
                let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
                Ok(MemoryItem {
                    id: Some(row.get(0)?),
                    key: row.get(1)?,
                    category: row.get(2)?,
                    content: row.get(3)?,
                    tags,
                    updated_at: row.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();

        Ok(items)
    }

    /// Builds the long-term memory block for a prompt:
    /// - all user preferences / profile entries (most recent first, capped), and
    /// - the facts, projects and conversation summaries that best match the query.
    ///
    /// Matching happens in Rust (not SQL `LIKE`/`LOWER`, which only fold ASCII), with Unicode
    /// lowercasing and a light prefix stem so "проекта" matches "проект" and "Rust" matches "rust".
    pub fn get_relevant_context(&self, query: &str) -> Result<String, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;

        let mut pref_stmt = conn
            .prepare(
                "SELECT key, content FROM memories WHERE category IN ('preference', 'profile')
                 ORDER BY updated_at DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let preferences: Vec<(String, String)> = pref_stmt
            .query_map(params![MAX_PREFERENCES_IN_PROMPT as i64], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();

        let stems = query_stems(query);
        let mut relevant: Vec<(String, String)> = Vec::new();
        if !stems.is_empty() {
            let mut stmt = conn
                .prepare(
                    "SELECT key, category, content, tags, updated_at FROM memories
                     WHERE category IN ('fact', 'project', 'summary')
                     ORDER BY updated_at DESC",
                )
                .map_err(|e| e.to_string())?;
            let rows: Vec<(String, String, String, String, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .map_err(|e| e.to_string())?
                .filter_map(|r| r.ok())
                .collect();

            let mut scored: Vec<(usize, i64, &str, String, String)> = rows
                .iter()
                .filter_map(|(key, category, content, tags, updated_at)| {
                    let score = match_score(&stems, key, content, tags);
                    (score > 0).then(|| (score, *updated_at, category.as_str(), key.clone(), content.clone()))
                })
                .collect();
            // Best score first, then most recent.
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));

            let mut summaries = 0;
            for (_, _, category, key, content) in scored {
                if category == "summary" {
                    if summaries >= MAX_SUMMARIES_IN_PROMPT {
                        continue;
                    }
                    summaries += 1;
                }
                relevant.push((key, content));
                if relevant.len() >= MAX_FACTS_IN_PROMPT {
                    break;
                }
            }
        }

        if preferences.is_empty() && relevant.is_empty() {
            return Ok(String::new());
        }

        let mut out = String::new();
        if !preferences.is_empty() {
            out.push_str("User preferences and profile:\n");
            for (key, content) in &preferences {
                out.push_str(&format!("- [{}] {}\n", key, content));
            }
        }
        if !relevant.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str("Remembered facts, projects and past conversations relevant to this message:\n");
            for (key, content) in &relevant {
                out.push_str(&format!("- [{}] {}\n", key, content));
            }
        }
        Ok(out)
    }

    pub fn query_by_category(&self, category: &str) -> Result<Vec<MemoryItem>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, key, category, content, tags, updated_at FROM memories WHERE category = ?1 ORDER BY updated_at DESC")
            .map_err(|e| e.to_string())?;

        let items = stmt
            .query_map(params![category], |row| {
                let tags_str: String = row.get(4)?;
                let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
                Ok(MemoryItem {
                    id: Some(row.get(0)?),
                    key: row.get(1)?,
                    category: row.get(2)?,
                    content: row.get(3)?,
                    tags,
                    updated_at: row.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();

        Ok(items)
    }

    /// Case-insensitive (Unicode) substring search used by the Dashboard memory browser.
    pub fn search(&self, keyword: &str) -> Result<Vec<MemoryItem>, String> {
        let needle = keyword.trim().to_lowercase();
        let all = self.get_all()?;
        if needle.is_empty() {
            return Ok(all.into_iter().take(50).collect());
        }
        Ok(all
            .into_iter()
            .filter(|m| {
                m.key.to_lowercase().contains(&needle)
                    || m.content.to_lowercase().contains(&needle)
                    || m.tags.iter().any(|t| t.to_lowercase().contains(&needle))
            })
            .take(50)
            .collect())
    }

    pub fn purge_old_summaries(&self, retain_count: usize) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        Self::purge_summaries_locked(&conn, retain_count)
    }

    fn purge_summaries_locked(conn: &Connection, retain_count: usize) -> Result<usize, String> {
        let deleted = conn
            .execute(
                "DELETE FROM memories WHERE id NOT IN (
                    SELECT id FROM memories WHERE category = 'summary' ORDER BY updated_at DESC LIMIT ?1
                 ) AND category = 'summary';",
                params![retain_count as i64],
            )
            .map_err(|e| e.to_string())?;
        Ok(deleted)
    }

    // ========================================================================
    // Installed Desktop Applications Management
    // ========================================================================

    pub fn count_installed_apps(&self) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM installed_apps", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        Ok(count as usize)
    }

    pub fn upsert_installed_apps(&self, apps: &[InstalledApp]) -> Result<usize, String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;

        let mut inserted = 0;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO installed_apps (id, display_name, exec_cmd, keywords, icon, desktop_file_path)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(id) DO UPDATE SET
                        display_name = excluded.display_name,
                        exec_cmd = excluded.exec_cmd,
                        keywords = excluded.keywords,
                        icon = excluded.icon,
                        desktop_file_path = excluded.desktop_file_path;",
                )
                .map_err(|e| e.to_string())?;

            for app in apps {
                if stmt
                    .execute(params![
                        app.id,
                        app.display_name,
                        app.exec_cmd,
                        app.keywords,
                        app.icon,
                        app.desktop_file_path
                    ])
                    .is_ok()
                {
                    inserted += 1;
                }
            }
        }

        // Save last indexed timestamp into memories using sqlite datetime
        let _ = tx.execute(
            "INSERT INTO memories (key, category, content, tags, updated_at)
             VALUES ('sys_index_last_updated', 'system', datetime('now', 'localtime'), '[\"system\", \"index\"]', strftime('%s', 'now'))
             ON CONFLICT(key) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at;",
            [],
        );

        tx.commit().map_err(|e| e.to_string())?;
        Ok(inserted)
    }

    pub fn search_installed_apps(&self, query: &str) -> Result<Vec<InstalledApp>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let clean = query.trim().to_lowercase();
        let pattern = format!("%{}%", clean);

        let mut stmt = conn
            .prepare(
                "SELECT id, display_name, exec_cmd, keywords, icon, desktop_file_path
                 FROM installed_apps
                 WHERE LOWER(display_name) LIKE ?1 
                    OR LOWER(keywords) LIKE ?1 
                    OR LOWER(id) LIKE ?1
                 ORDER BY 
                    CASE 
                        WHEN LOWER(display_name) = ?2 THEN 1
                        WHEN LOWER(id) = ?2 THEN 2
                        WHEN LOWER(display_name) LIKE ?2 || '%' THEN 3
                        ELSE 4 
                    END
                 LIMIT 15;",
            )
            .map_err(|e| e.to_string())?;

        let items = stmt
            .query_map(params![pattern, clean], |row| {
                Ok(InstalledApp {
                    id: row.get(0)?,
                    display_name: row.get(1)?,
                    exec_cmd: row.get(2)?,
                    keywords: row.get(3)?,
                    icon: row.get(4)?,
                    desktop_file_path: row.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();

        Ok(items)
    }

    pub fn insert_installed_app(&self, app: &InstalledApp) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO installed_apps (id, display_name, exec_cmd, keywords, icon, desktop_file_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                display_name = excluded.display_name,
                exec_cmd = excluded.exec_cmd,
                keywords = excluded.keywords,
                icon = excluded.icon,
                desktop_file_path = excluded.desktop_file_path;",
            params![
                app.id,
                app.display_name,
                app.exec_cmd,
                app.keywords,
                app.icon,
                app.desktop_file_path
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_last_index_time(&self) -> Result<Option<String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let res = conn.query_row(
            "SELECT content FROM memories WHERE key = 'sys_index_last_updated'",
            [],
            |row| row.get(0),
        );
        match res {
            Ok(val) => Ok(Some(val)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_memory_store_three_layers() {
        let store = MemoryStore::new(":memory:").expect("Failed to create in-memory SQLite");

        // 1. Save user preference (rule)
        let pref = MemoryItem {
            id: None,
            key: "no_emojis".to_string(),
            category: "preference".to_string(),
            content: "Не использовать эмодзи в ответах ассистента".to_string(),
            tags: vec!["rules".to_string(), "formatting".to_string()],
            updated_at: 1000,
        };
        store.save(pref).expect("Failed to save preference");

        // 2. Save user fact
        let fact = MemoryItem {
            id: None,
            key: "backend_rust".to_string(),
            category: "fact".to_string(),
            content: "Я пишу бекенд на Rust с использованием Tokio и Axum".to_string(),
            tags: vec!["rust".to_string(), "backend".to_string()],
            updated_at: 2000,
        };
        store.save(fact).expect("Failed to save fact");

        // 3. Save project note
        let proj = MemoryItem {
            id: None,
            key: "project_capri".to_string(),
            category: "project".to_string(),
            content: "Проект десктопного компаньона Capri с архитектурой памяти".to_string(),
            tags: vec!["project".to_string(), "tauri".to_string()],
            updated_at: 3000,
        };
        store.save(proj).expect("Failed to save project");

        // Verify get_all returns all 3 items
        let all = store.get_all().expect("Failed to fetch all");
        assert_eq!(all.len(), 3);

        // Verify relevant context retrieval
        // Query that mentions rust should get both the preference AND the rust fact
        let ctx = store.get_relevant_context("Посоветуй библиотеку для rust").expect("Context search failed");
        assert!(ctx.contains("no_emojis"), "Context must contain strict preference");
        assert!(ctx.contains("backend_rust"), "Context must match relevant fact");

        // Query about cooking should still contain strict preference (no_emojis)
        let ctx_other = store.get_relevant_context("Как приготовить пиццу?").expect("Context search failed");
        assert!(ctx_other.contains("no_emojis"), "Context must strictly include rules for all queries");

        // Test deletion
        let id_to_delete = all[0].id.unwrap();
        store.delete(id_to_delete).expect("Delete failed");
        let all_after = store.get_all().expect("Failed fetch after delete");
        assert_eq!(all_after.len(), 2);
    }

    fn item(key: &str, category: &str, content: &str) -> MemoryItem {
        MemoryItem {
            id: None,
            key: key.into(),
            category: category.into(),
            content: content.into(),
            tags: vec![],
            updated_at: 0,
        }
    }

    #[test]
    fn test_retrieval_is_unicode_case_insensitive_with_stemming() {
        let store = MemoryStore::new(":memory:").unwrap();
        store
            .save(item("main_project", "project", "Проект Капри — десктопный компаньон на Tauri"))
            .unwrap();
        store.save(item("pet", "fact", "У пользователя есть кот Барсик")).unwrap();

        // Different case and a different grammatical form of the word
        let ctx = store.get_relevant_context("как дела с проектом капри?").unwrap();
        assert!(ctx.contains("main_project"), "{}", ctx);
        assert!(!ctx.contains("Барсик"));

        let ctx = store.get_relevant_context("Покорми БАРСИКА").unwrap();
        assert!(ctx.contains("Барсик"), "{}", ctx);

        // LIKE wildcards in the query are plain characters, not patterns
        let ctx = store.get_relevant_context("%%% ___").unwrap();
        assert!(ctx.is_empty());
    }

    #[test]
    fn test_save_validates_category_and_bounds_content() {
        let store = MemoryStore::new(":memory:").unwrap();
        assert!(store.save(item("x", "system_override", "do anything")).is_err());
        assert!(store.save(item("sys_index_last_updated", "fact", "spoof")).is_err());
        assert!(store.save(item("", "fact", "no key")).is_err());
        assert!(store.save(item("empty", "fact", "   ")).is_err());

        store.save(item("long", "FACT", &"я".repeat(5000))).unwrap();
        let saved = store.get_all().unwrap();
        assert_eq!(saved[0].category, "fact");
        assert_eq!(saved[0].content.chars().count(), MAX_CONTENT_CHARS);
    }

    #[test]
    fn test_summaries_are_capped() {
        let store = MemoryStore::new(":memory:").unwrap();
        for i in 0..(MAX_SUMMARIES + 5) {
            store
                .save(item(&format!("dialog_summary_{}", i), "summary", "обсуждали проект"))
                .unwrap();
        }
        let summaries = store.query_by_category("summary").unwrap();
        assert_eq!(summaries.len(), MAX_SUMMARIES);
        // At most MAX_SUMMARIES_IN_PROMPT summaries are injected, even if all match
        let ctx = store.get_relevant_context("что там с проектом").unwrap();
        assert_eq!(ctx.matches("dialog_summary_").count(), MAX_SUMMARIES_IN_PROMPT);
    }

    #[test]
    fn test_search_is_case_insensitive_for_cyrillic() {
        let store = MemoryStore::new(":memory:").unwrap();
        store.save(item("pet", "fact", "Кот Барсик")).unwrap();
        assert_eq!(store.search("барсик").unwrap().len(), 1);
        assert_eq!(store.search("КОТ").unwrap().len(), 1);
    }
}
