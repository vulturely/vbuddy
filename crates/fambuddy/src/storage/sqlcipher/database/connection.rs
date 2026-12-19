use super::Store;
use crate::domain::Error;
use rusqlite::Connection;
use std::path::Path;
impl Store {
    pub fn open(path: &Path, key: &[u8]) -> Result<Self, Error> {
        if key.len() != 32 {
            return Err(Error::Storage);
        }
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        let key = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
        db.pragma_update(None, "key", format!("x'{key}'"))?;
        let version: String = db.query_row("PRAGMA cipher_version", [], |r| r.get(0))?;
        if version.is_empty() {
            return Err(Error::Storage);
        }
        db.pragma_update(None, "cipher_memory_security", "ON")?;
        db.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA secure_delete=ON;
             PRAGMA temp_store=MEMORY;
             PRAGMA journal_mode=WAL;",
        )?;
        let schema: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if schema > 1 {
            return Err(Error::Storage);
        }
        db.execute_batch(include_str!("schema.sql"))?;
        let camera: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('devices') WHERE name='camera_enabled')",
            [],
            |r| r.get(0),
        )?;
        if !camera {
            db.execute(
                "ALTER TABLE devices ADD COLUMN camera_enabled INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        let captions: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('devices') WHERE name='captions_enabled')",
            [],
            |r| r.get(0),
        )?;
        if !captions {
            db.execute(
                "ALTER TABLE devices ADD COLUMN captions_enabled INTEGER NOT NULL DEFAULT 1",
                [],
            )?;
        }
        for (column, definition) in [
            ("screen_pin", "TEXT"),
            ("screen_pin_failures", "INTEGER NOT NULL DEFAULT 0"),
            ("screen_pin_locked_until", "INTEGER NOT NULL DEFAULT 0"),
            ("auto_update", "INTEGER NOT NULL DEFAULT 0"),
            ("installed_version", "TEXT NOT NULL DEFAULT ''"),
            ("available_version", "TEXT NOT NULL DEFAULT ''"),
            ("update_state", "INTEGER NOT NULL DEFAULT 0"),
            ("update_requested", "INTEGER NOT NULL DEFAULT 0"),
            // The installed SAP license token; NULL without a license.
            ("license", "TEXT"),
            // The parent's AI mode (gateway.proto AiMode); 0 until one is chosen.
            ("ai_mode", "INTEGER NOT NULL DEFAULT 0"),
            // The screen as the device last reported it (gateway.proto ScreenStatus), and
            // a parent's change waiting for the device (JSON; NULL when none).
            ("screen_reported", "INTEGER NOT NULL DEFAULT 0"),
            ("screen_volume", "INTEGER NOT NULL DEFAULT 0"),
            ("screen_theme", "INTEGER NOT NULL DEFAULT 0"),
            ("screen_muted", "INTEGER NOT NULL DEFAULT 0"),
            ("screen_request", "TEXT"),
            // The parent's name for the Buddy (docs/buddy-mesh.md); empty until given.
            ("name", "TEXT NOT NULL DEFAULT ''"),
            // A parent's latest request to enroll a voice (JSON; NULL when none).
            ("enrollment", "TEXT"),
        ] {
            add_column_if_missing(&db, "devices", column, definition)?;
        }
        for (column, definition) in [
            // When the phone paired, and when its session was last renewed, which is when
            // the app was last used. Milliseconds, and 0 in a database that paired the
            // phone before the hub recorded either, where the age of the session is
            // unknown rather than zero.
            ("paired", "INTEGER NOT NULL DEFAULT 0"),
            ("seen", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            add_column_if_missing(&db, "phones", column, definition)?;
        }
        for (column, definition) in [
            ("label_name", "TEXT NOT NULL DEFAULT ''"),
            ("label_role", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            // Parents' names for enrolled voices; unlabelled voices are children.
            add_column_if_missing(&db, "speakers", column, definition)?;
        }
        for (column, definition) in [
            // Older rows match no destination revision and are never sent.
            ("revision", "TEXT NOT NULL DEFAULT ''"),
            ("away", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            add_column_if_missing(&db, "conversation_exchanges", column, definition)?;
        }
        let video: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('talks') WHERE name='video')",
            [],
            |r| r.get(0),
        )?;
        if !video {
            db.execute(
                "ALTER TABLE talks ADD COLUMN video INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        migrate_vulture_provider(&db)?;
        Ok(Self { db })
    }
}

/// Adds a column that older databases lack. Table and column names are fixed literals.
fn add_column_if_missing(
    db: &rusqlite::Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), Error> {
    let present: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
        [table, column],
        |r| r.get(0),
    )?;
    if !present {
        db.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
            [],
        )?;
    }
    Ok(())
}

/// AI through Vulture was replaced by Family AI on a parent device, which needs no key,
/// endpoint or model. Stored Vulture configurations move to it, and questions still in
/// flight under the old configuration are cancelled, as any provider change does.
fn migrate_vulture_provider(db: &rusqlite::Connection) -> Result<(), Error> {
    db.execute_batch(
        "UPDATE turns SET completed=1,body=NULL,stage='Cancelled'
         WHERE completed=0
         AND stage IN ('QuestionPending','QuestionApproved','AwaitingAnswer')
         AND device IN (
             SELECT device FROM device_providers
             WHERE json_extract(config,'$.provider')='vulture'
             UNION
             SELECT d.id FROM devices d JOIN providers p ON p.family=d.family
             WHERE json_extract(p.config,'$.provider')='vulture'
             AND NOT EXISTS(SELECT 1 FROM device_providers x WHERE x.device=d.id));
         UPDATE device_providers SET
             config=json_set(config,'$.provider','parent_device','$.model','',
                 '$.endpoint','','$.api_key',''),
             destination='Family AI on a parent device'
         WHERE json_extract(config,'$.provider')='vulture';
         UPDATE providers SET
             config=json_set(config,'$.provider','parent_device','$.model','',
                 '$.endpoint','','$.api_key',''),
             destination='Family AI on a parent device'
         WHERE json_extract(config,'$.provider')='vulture';",
    )?;
    Ok(())
}
