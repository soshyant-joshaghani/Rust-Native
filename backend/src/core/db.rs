//! Postgres pool and plain-SQL migrations.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use sha2::{Digest, Sha256};
use sqlx::postgres::{PgConnectOptions, PgConnection, PgPool, PgPoolOptions};
use sqlx::Connection;

use crate::core::config::Settings;
use crate::core::error::ApiError;

/// The advisory lock every API instance takes before migrating. Shared by the FoxG backends.
const MIGRATION_LOCK: i64 = 727_274_001;

/// Map a database error to a 500 (details are logged, not returned).
pub fn db_err(err: sqlx::Error) -> ApiError {
    ApiError::internal(err)
}

/// Connect to Postgres, retrying for up to about a minute while it starts.
pub async fn connect_pool(settings: &Settings) -> anyhow::Result<PgPool> {
    let mut options = PgConnectOptions::new()
        .host(&settings.postgres_server)
        .port(settings.postgres_port)
        .username(&settings.postgres_user)
        .password(&settings.postgres_password)
        .database(&settings.postgres_db);
    // A query that never ends would keep its connection until the pool has none left.
    if settings.postgres_command_timeout > 0 {
        let timeout = format!("{}s", settings.postgres_command_timeout);
        options = options.options([("statement_timeout", timeout)]);
    }

    let mut last_error: Option<sqlx::Error> = None;
    for attempt in 1..=30u32 {
        let result = PgPoolOptions::new()
            .max_connections(settings.postgres_max_pool_size.max(1))
            .acquire_timeout(Duration::from_secs(15))
            .idle_timeout(Duration::from_secs(600))
            .max_lifetime(Duration::from_secs(1800))
            .connect_with(options.clone())
            .await;
        match result {
            Ok(pool) => return Ok(pool),
            Err(err) => {
                tracing::warn!("postgres not ready (attempt {}/30): {}", attempt, err);
                last_error = Some(err);
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
    match last_error {
        Some(err) => Err(anyhow::anyhow!("could not connect to postgres: {}", err)),
        None => Err(anyhow::anyhow!("could not connect to postgres")),
    }
}

/// `MIGRATIONS_DIR`, then `./migrations`, then `../migrations` (and `./backend/migrations`).
pub fn find_migrations_dir(explicit: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = explicit {
        candidates.push(PathBuf::from(dir));
    }
    candidates.push(PathBuf::from("./migrations"));
    candidates.push(PathBuf::from("../migrations"));
    candidates.push(PathBuf::from("./backend/migrations"));
    candidates.into_iter().find(|p| p.is_dir())
}

/// SHA-256 of a migration's text, with line endings normalised so that a Windows checkout and a
/// Linux image agree.
fn checksum(sql: &str) -> String {
    let text = sql
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

struct Migration {
    name: String,
    sql: String,
    checksum: String,
}

/// Every `*.sql` file of the directory, in name order.
fn read_migrations(dir: &Path) -> anyhow::Result<Vec<Migration>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("sql") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let sql = std::fs::read_to_string(&path)
            .with_context(|| format!("could not read migration {name}"))?;
        files.push(Migration {
            name: name.to_string(),
            checksum: checksum(&sql),
            sql,
        });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// What to do when the migration files no longer match what ran on this database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriftDecision {
    /// Nothing changed (or nothing ran yet): apply what is new and go on.
    Proceed,
    /// `local` only: warn, the database keeps its old shape.
    Warn,
    /// Drop everything and apply every file again. Disposable environments only.
    Reset,
    /// Do not start. The message says why.
    Refuse(String),
}

/// The rule for drifted migrations, in one place so it can be tested without a database.
///
/// `drift` names the files that changed after they ran, or that ran and are gone from disk.
/// `reset_target` is `DB_RESET_ON_MIGRATION_CHANGE`: the name of the one database that may be wiped.
/// It is read **only when there is drift**: an ordinary deploy, one that merely adds a migration,
/// never wipes anything however the variable is set.
pub fn decide_drift(
    drift: &[String],
    is_local: bool,
    database: &str,
    reset_target: Option<&str>,
) -> DriftDecision {
    if drift.is_empty() {
        return DriftDecision::Proceed;
    }
    let files = drift.join(", ");
    if let Some(target) = reset_target.map(str::trim).filter(|t| !t.is_empty()) {
        if target == database {
            return DriftDecision::Reset;
        }
        // Whoever set it expected a wipe that is not going to happen: say so instead of ignoring it.
        return DriftDecision::Refuse(format!(
            "migration changed after it ran or is gone: {files}. DB_RESET_ON_MIGRATION_CHANGE names              `{target}` but this database is `{database}`, so nothing was wiped"
        ));
    }
    if is_local {
        return DriftDecision::Warn;
    }
    DriftDecision::Refuse(format!(
        "migration changed after it ran or is gone: {files}. The database never got the edit; restore          the file and put the change in a new migration (or, on a disposable environment only, set          DB_RESET_ON_MIGRATION_CHANGE to the database name)"
    ))
}

/// Apply every migration that is not yet in `schema_migrations`, each in its own transaction.
///
/// A file that was edited after it ran (or an applied one that is gone) is drift: see
/// [`decide_drift`]. The database never receives such an edit, and the code would go on believing
/// it had, so outside `local` the start is refused unless the environment opted in to a rebuild.
pub async fn run_migrations(pool: &PgPool, dir: &Path, settings: &Settings) -> anyhow::Result<()> {
    let files = read_migrations(dir)?;
    // A connection of its own: the lock belongs to the session, so closing it releases the lock
    // even when a migration fails.
    let mut conn = pool.acquire().await?.detach();
    let result = migrate(&mut conn, &files, settings).await;
    if let Err(err) = conn.close().await {
        tracing::debug!("closing the migration connection failed: {}", err);
    }
    result
}

async fn applied_migrations(conn: &mut PgConnection) -> anyhow::Result<HashMap<String, String>> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (         name text PRIMARY KEY,          checksum text NOT NULL,          applied_at timestamptz NOT NULL DEFAULT now())",
    )
    .execute(&mut *conn)
    .await?;
    Ok(
        sqlx::query_as::<_, (String, String)>("SELECT name, checksum FROM schema_migrations")
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .collect(),
    )
}

/// Files whose checksum differs from the recorded one, then recorded files with no file.
fn find_drift(files: &[Migration], applied: &HashMap<String, String>) -> Vec<String> {
    let mut drift: Vec<String> = files
        .iter()
        .filter(|file| {
            applied
                .get(&file.name)
                .is_some_and(|ran| *ran != file.checksum)
        })
        .map(|file| file.name.clone())
        .collect();
    let mut gone: Vec<String> = applied
        .keys()
        .filter(|name| !files.iter().any(|file| &file.name == *name))
        .map(|name| format!("{name} (file gone)"))
        .collect();
    gone.sort();
    drift.extend(gone);
    drift
}

async fn migrate(
    conn: &mut PgConnection,
    files: &[Migration],
    settings: &Settings,
) -> anyhow::Result<()> {
    // Neither a long migration nor waiting for another instance's may hit the statement timeout.
    sqlx::query("SET statement_timeout = 0")
        .execute(&mut *conn)
        .await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK)
        .execute(&mut *conn)
        .await?;

    let mut applied = applied_migrations(conn).await?;

    // Every applied file is checked before any new one runs.
    let drift = find_drift(files, &applied);
    match decide_drift(
        &drift,
        settings.is_local(),
        &settings.postgres_db,
        settings.db_reset_on_migration_change.as_deref(),
    ) {
        DriftDecision::Proceed => {}
        DriftDecision::Warn => tracing::warn!(
            "migration changed after it ran or is gone: {}; the database kept its old shape,              reset your local database",
            drift.join(", ")
        ),
        DriftDecision::Refuse(message) => anyhow::bail!(message),
        DriftDecision::Reset => {
            tracing::warn!(
                "migration drift ({}); DB_RESET_ON_MIGRATION_CHANGE matches `{}`: wiping the database                  and applying every migration again",
                drift.join(", "),
                settings.postgres_db
            );
            sqlx::raw_sql("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
                .execute(&mut *conn)
                .await?;
            applied = applied_migrations(conn).await?;
        }
    }

    for file in files
        .iter()
        .filter(|file| !applied.contains_key(&file.name))
    {
        tracing::info!("applying migration {}", file.name);
        let mut tx = conn.begin().await?;
        sqlx::raw_sql(&file.sql)
            .execute(&mut *tx)
            .await
            .with_context(|| format!("migration {} failed", file.name))?;
        sqlx::query("INSERT INTO schema_migrations (name, checksum) VALUES ($1, $2)")
            .bind(&file.name)
            .bind(&file.checksum)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}
