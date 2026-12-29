use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use hub_core::{Db, DbError, Row, Statement, Value};
use rusqlite::{Connection, types::ValueRef};
use thiserror::Error;

/// Applied in order; `PRAGMA user_version` records how many have run.
const MIGRATIONS: &[&str] = &[
    include_str!("../../../migrations/0001_initial.sql"),
    include_str!("../../../migrations/0002_ceremony_expiry.sql"),
    include_str!("../../../migrations/0003_push.sql"),
    include_str!("../../../migrations/0004_commands.sql"),
];

#[derive(Debug, Error)]
pub enum OpenError {
    #[error("database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("could not prepare the data directory: {0}")]
    Io(#[from] std::io::Error),
    #[error("this database was written by a newer version of turtty; upgrade before opening it")]
    TooNew,
}

/// One connection behind a lock: SQLite serialises writers anyway, and this hub serves few people.
#[derive(Clone)]
pub struct Sqlite {
    connection: Arc<Mutex<Connection>>,
}

impl Sqlite {
    /// Opens or creates the database, backing it up before any migration.
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        if let Some(parent) = path.parent() {
            create_private_dir(parent)?;
        }
        create_private_file(path)?;
        Self::prepare(Connection::open(path)?, Some(path))
    }

    pub fn in_memory() -> Result<Self, OpenError> {
        Self::prepare(Connection::open_in_memory()?, None)
    }

    fn prepare(mut connection: Connection, path: Option<&Path>) -> Result<Self, OpenError> {
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let version = version as usize;
        if version > MIGRATIONS.len() {
            return Err(OpenError::TooNew);
        }
        if let Some(path) = path
            && (1..MIGRATIONS.len()).contains(&version)
        {
            let backup = backup_path(path, version);
            let _ = std::fs::remove_file(&backup);
            // SQLite accepts an empty file here, and would create its own readable by others.
            create_private_file(&backup)?;
            connection.execute("VACUUM INTO ?1", [backup.to_string_lossy()])?;
            tracing::info!(backup = %backup.display(), "backed up the database before upgrading it");
        }
        for (index, migration) in MIGRATIONS.iter().enumerate().skip(version) {
            let transaction = connection.transaction()?;
            transaction.execute_batch(migration)?;
            transaction.pragma_update(None, "user_version", index as u32 + 1)?;
            transaction.commit()?;
        }
        Ok(Self { connection: Arc::new(Mutex::new(connection)) })
    }

    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, DbError> {
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            // Every write is a transaction, so a panic elsewhere cannot leave a partial one.
            let mut connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
            work(&mut connection)
        })
        .await
        .map_err(|error| DbError(error.to_string()))?
        .map_err(|error| DbError(error.to_string()))
    }
}

fn backup_path(path: &Path, version: usize) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".v{version}.backup"));
    name.into()
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path)
}

#[cfg(unix)]
fn create_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path).map(drop)
}

fn bind(statement: &Statement) -> Vec<rusqlite::types::Value> {
    use rusqlite::types::Value as Sql;
    let convert = |value: &Value| match value {
        Value::Null => Sql::Null,
        Value::Int(number) => Sql::Integer(*number),
        Value::Text(text) => Sql::Text(text.clone()),
    };
    statement.params.iter().map(convert).collect()
}

fn to_json(value: ValueRef<'_>) -> serde_json::Value {
    match value {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(number) => number.into(),
        ValueRef::Real(number) => number.into(),
        ValueRef::Text(text) => String::from_utf8_lossy(text).into(),
        ValueRef::Blob(_) => unreachable!("the schema has no blobs"),
    }
}

impl Db for Sqlite {
    async fn query(&self, statement: Statement) -> Result<Vec<Row>, DbError> {
        self.run(move |connection| {
            let mut prepared = connection.prepare_cached(statement.sql)?;
            let names: Vec<String> = prepared.column_names().map(str::to_owned).collect();
            let mut rows = prepared.query(rusqlite::params_from_iter(bind(&statement)))?;
            let mut result = Vec::new();
            while let Some(row) = rows.next()? {
                let mut object = Row::new();
                for (index, name) in names.iter().enumerate() {
                    object.insert(name.clone(), to_json(row.get_ref(index)?));
                }
                result.push(object);
            }
            Ok(result)
        })
        .await
    }

    async fn execute(&self, statements: Vec<Statement>) -> Result<Vec<bool>, DbError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            let mut changed = Vec::with_capacity(statements.len());
            for statement in &statements {
                let mut prepared = transaction.prepare_cached(statement.sql)?;
                changed.push(prepared.execute(rusqlite::params_from_iter(bind(statement)))? > 0);
            }
            transaction.commit()?;
            Ok(changed)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::sql;

    #[test]
    fn refuses_a_newer_schema_and_keeps_files_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/hub.sqlite");
        drop(Sqlite::open(&path).unwrap());
        drop(Sqlite::open(&path).expect("reopening is harmless"));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        Connection::open(&path).unwrap().pragma_update(None, "user_version", 999).unwrap();
        assert!(matches!(Sqlite::open(&path), Err(OpenError::TooNew)));
    }

    #[test]
    fn upgrades_an_older_database_after_a_private_backup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hub.sqlite");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(MIGRATIONS[0]).unwrap();
        old.execute("INSERT INTO users (id, name, created_at) VALUES ('a', 'a', 0)", []).unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        drop(old);
        drop(Sqlite::open(&path).unwrap());
        let backup = backup_path(&path, 1);
        assert_eq!(std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o600);
        for (file, version) in [(&path, MIGRATIONS.len() as u32), (&backup, 1)] {
            let db = Connection::open(file).unwrap();
            let found: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
            let users: u32 = db.query_row("SELECT count(*) FROM users", [], |row| row.get(0)).unwrap();
            assert_eq!((found, users), (version, 1), "{}", file.display());
        }
    }

    #[tokio::test]
    async fn a_failing_batch_changes_nothing() {
        let db = Sqlite::in_memory().unwrap();
        let add =
            |id: &str| sql!("INSERT INTO users (id, name, is_admin, created_at) VALUES (?1, ?1, 0, 0)", id);
        assert!(db.execute(vec![add("a"), add("a")]).await.is_err());
        assert!(db.query(sql!("SELECT * FROM users")).await.unwrap().is_empty());
        assert_eq!(db.execute(vec![add("a")]).await.unwrap(), [true]);
    }
}
