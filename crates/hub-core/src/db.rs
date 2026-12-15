use serde::de::DeserializeOwned;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Null,
    Int(i64),
    Text(String),
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<&String> for Value {
    fn from(value: &String) -> Self {
        Self::Text(value.clone())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

/// SQL is always a literal; every runtime value is a bound parameter (`?1`, `?2`, ...).
#[derive(Debug, Clone)]
pub struct Statement {
    pub sql: &'static str,
    pub params: Vec<Value>,
}

#[macro_export]
macro_rules! sql {
    ($sql:literal $(, $param:expr)* $(,)?) => {
        $crate::Statement { sql: $sql, params: vec![$($crate::Value::from($param)),*] }
    };
}

pub type Row = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Error)]
#[error("database: {0}")]
pub struct DbError(pub String);

/// SQLite, whether embedded or D1.
pub trait Db: Send + Sync {
    fn query(&self, statement: Statement) -> impl Future<Output = Result<Vec<Row>, DbError>> + Send;

    /// Runs the statements in one transaction and returns whether each one changed anything. Not how
    /// many rows, because D1 also counts those removed by cascades. D1 offers no interactive
    /// transactions either, so conditions must live inside the statements.
    fn execute(&self, statements: Vec<Statement>) -> impl Future<Output = Result<Vec<bool>, DbError>> + Send;
}

pub(crate) async fn all<T: DeserializeOwned>(db: &impl Db, statement: Statement) -> Result<Vec<T>, DbError> {
    let rows = db.query(statement).await?;
    rows.into_iter()
        .map(|row| serde_json::from_value(row.into()).map_err(|e| DbError(e.to_string())))
        .collect()
}

pub(crate) async fn one<T: DeserializeOwned>(
    db: &impl Db,
    statement: Statement,
) -> Result<Option<T>, DbError> {
    Ok(all(db, statement).await?.into_iter().next())
}
