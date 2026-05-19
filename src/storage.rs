use crate::model::Symbol;
use crate::util::now;
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

pub fn migrate(db: &Path) -> Result<(), String> {
    let conn = connect(db)?;
    conn.execute_batch(
        "
        create table if not exists workspaces (
            root text primary key,
            created_at integer not null
        );
        create table if not exists symbols (
            root text not null,
            key text not null,
            project text not null,
            path text not null,
            name text not null,
            kind text not null,
            scope text not null,
            start_line integer not null,
            end_line integer not null,
            body_hash text not null,
            calls_csv text not null,
            scanned_at integer not null,
            primary key (root, key)
        );
        create table if not exists reviews (
            root text not null,
            key text not null,
            reviewed_hash text not null,
            reviewed_at integer not null,
            primary key (root, key)
        );
        create table if not exists review_dependencies (
            root text not null,
            key text not null,
            dependency_key text not null,
            dependency_hash text not null,
            primary key (root, key, dependency_key)
        );
        ",
    )
    .map_err(storage_error)
}

pub fn ensure_workspace(db: &Path, root: &Path) -> Result<(), String> {
    let conn = connect(db)?;
    conn.execute(
        "insert or ignore into workspaces (root, created_at) values (?1, ?2)",
        params![root.to_string_lossy(), now() as i64],
    )
    .map_err(storage_error)?;
    Ok(())
}

pub fn replace_symbols(db: &Path, root: &Path, symbols: &[Symbol]) -> Result<(), String> {
    let mut conn = connect(db)?;
    let tx = conn.transaction().map_err(storage_error)?;
    let root_text = root.to_string_lossy().to_string();
    tx.execute("delete from symbols where root = ?1", params![root_text])
        .map_err(storage_error)?;
    let scanned_at = now() as i64;
    {
        let mut statement = tx
            .prepare(
                "
                insert into symbols (
                    root, key, project, path, name, kind, scope, start_line, end_line,
                    body_hash, calls_csv, scanned_at
                ) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                ",
            )
            .map_err(storage_error)?;
        for symbol in symbols {
            statement
                .execute(params![
                    root_text,
                    symbol.key(),
                    symbol.project,
                    symbol.path,
                    symbol.name,
                    symbol.kind,
                    symbol.scope,
                    symbol.start_line as i64,
                    symbol.end_line as i64,
                    symbol.body_hash,
                    symbol.calls.join(","),
                    scanned_at,
                ])
                .map_err(storage_error)?;
        }
    }
    tx.commit().map_err(storage_error)
}

pub fn load_symbols(db: &Path, root: &Path) -> Result<Vec<Symbol>, String> {
    let conn = connect(db)?;
    let mut statement = conn
        .prepare(
            "
            select project, path, name, kind, scope, start_line, end_line, body_hash, calls_csv
            from symbols
            where root = ?1
            order by path, start_line
            ",
        )
        .map_err(storage_error)?;
    let rows = statement
        .query_map(params![root.to_string_lossy()], |row| {
            let calls_csv: String = row.get(8)?;
            Ok(Symbol {
                project: row.get(0)?,
                path: row.get(1)?,
                name: row.get(2)?,
                kind: row.get(3)?,
                scope: row.get(4)?,
                start_line: row.get::<_, i64>(5)? as usize,
                end_line: row.get::<_, i64>(6)? as usize,
                body_hash: row.get(7)?,
                calls: split_calls(&calls_csv),
            })
        })
        .map_err(storage_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)
}

pub fn load_reviews(db: &Path, root: &Path) -> Result<HashMap<String, String>, String> {
    let conn = connect(db)?;
    let mut statement = conn
        .prepare("select key, reviewed_hash from reviews where root = ?1")
        .map_err(storage_error)?;
    let rows = statement
        .query_map(params![root.to_string_lossy()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(storage_error)?;
    rows.collect::<Result<HashMap<_, _>, _>>()
        .map_err(storage_error)
}

pub fn load_dependencies(
    db: &Path,
    root: &Path,
) -> Result<HashMap<String, Vec<(String, String)>>, String> {
    let conn = connect(db)?;
    let mut statement = conn
        .prepare(
            "
            select key, dependency_key, dependency_hash
            from review_dependencies
            where root = ?1
            ",
        )
        .map_err(storage_error)?;
    let rows = statement
        .query_map(params![root.to_string_lossy()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(storage_error)?;
    let mut dependencies: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for row in rows {
        let (key, dependency_key, dependency_hash) = row.map_err(storage_error)?;
        dependencies
            .entry(key)
            .or_default()
            .push((dependency_key, dependency_hash));
    }
    Ok(dependencies)
}

pub fn save_review(
    db: &Path,
    root: &Path,
    symbol: &Symbol,
    dependencies: &[&Symbol],
) -> Result<(), String> {
    let mut conn = connect(db)?;
    let tx = conn.transaction().map_err(storage_error)?;
    let root_text = root.to_string_lossy().to_string();
    tx.execute(
        "
        insert into reviews (root, key, reviewed_hash, reviewed_at)
        values (?1, ?2, ?3, ?4)
        on conflict(root, key) do update set
            reviewed_hash = excluded.reviewed_hash,
            reviewed_at = excluded.reviewed_at
        ",
        params![root_text, symbol.key(), symbol.body_hash, now() as i64],
    )
    .map_err(storage_error)?;
    tx.execute(
        "delete from review_dependencies where root = ?1 and key = ?2",
        params![root_text, symbol.key()],
    )
    .map_err(storage_error)?;
    {
        let mut statement = tx
            .prepare(
                "
                insert or replace into review_dependencies (
                    root, key, dependency_key, dependency_hash
                ) values (?1, ?2, ?3, ?4)
                ",
            )
            .map_err(storage_error)?;
        for dependency in dependencies {
            statement
                .execute(params![
                    root_text,
                    symbol.key(),
                    dependency.key(),
                    dependency.body_hash,
                ])
                .map_err(storage_error)?;
        }
    }
    tx.commit().map_err(storage_error)
}

pub fn delete_review(db: &Path, root: &Path, key: &str) -> Result<(), String> {
    let mut conn = connect(db)?;
    let tx = conn.transaction().map_err(storage_error)?;
    let root_text = root.to_string_lossy().to_string();
    tx.execute(
        "delete from review_dependencies where root = ?1 and key = ?2",
        params![root_text, key],
    )
    .map_err(storage_error)?;
    tx.execute(
        "delete from reviews where root = ?1 and key = ?2",
        params![root_text, key],
    )
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

fn connect(db: &Path) -> Result<Connection, String> {
    if let Some(parent) = db.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let conn = Connection::open(db).map_err(storage_error)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(storage_error)?;
    Ok(conn)
}

fn split_calls(value: &str) -> Vec<String> {
    if value.is_empty() {
        Vec::new()
    } else {
        value.split(',').map(ToString::to_string).collect()
    }
}

fn storage_error(error: rusqlite::Error) -> String {
    format!("sqlite error: {error}")
}
