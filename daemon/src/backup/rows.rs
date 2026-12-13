//! Row counts of a plain SQLite database in a backup: one count per table,
//! taken on the archived copy when the backup is made and taken again by
//! `verify` on the restored file. The KB stores are counted by node instead
//! (`create::count_nodes`); every other database is counted here, whatever its
//! schema, so a database added to the backup later is counted without a list
//! to keep in step.

use std::collections::BTreeMap;
use std::path::Path;

/// Rows per table of the database at `path`, opened read-only. SQLite's own
/// tables (`sqlite_%`) are left out. The path must exist: opening a missing
/// file read-only fails, so a missing database is an error, never zero rows.
pub(crate) fn count_rows(path: &Path) -> Result<BTreeMap<String, u64>, String> {
    if !path.is_file() {
        return Err(format!("no database at {}", path.display()));
    }
    let flags = sqlite::OpenFlags::new().with_read_only();
    let conn = sqlite::Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    let mut tables = Vec::new();
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
        )
        .map_err(|e| e.to_string())?;
    while let sqlite::State::Row = stmt.next().map_err(|e| e.to_string())? {
        tables.push(stmt.read::<String, _>(0).map_err(|e| e.to_string())?);
    }
    let mut counts = BTreeMap::new();
    for table in tables {
        let quoted = table.replace('"', "\"\"");
        let mut stmt = conn
            .prepare(format!("SELECT count(*) FROM \"{quoted}\""))
            .map_err(|e| format!("{table}: {e}"))?;
        let rows = match stmt.next().map_err(|e| format!("{table}: {e}"))? {
            sqlite::State::Row => stmt.read::<i64, _>(0).map_err(|e| e.to_string())?,
            sqlite::State::Done => return Err(format!("{table}: no count returned")),
        };
        let rows = u64::try_from(rows).map_err(|_| format!("{table}: count {rows}"))?;
        counts.insert(table, rows);
    }
    Ok(counts)
}

/// The `key=number` key for the database archived at `file`:
/// `db.<file name without .db>`, every character outside `[A-Za-z0-9_.-]`
/// replaced by `_` as `store_key` does for KB names. Its number is the
/// database's total rows; each table is still compared on its own.
pub(crate) fn db_key(file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    let name = name.strip_suffix(".db").unwrap_or(name);
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    format!("db.{}", clean(name))
}
