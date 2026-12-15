use hub_core::{Db, DbError, Row, Statement, Value};
use worker::{D1Database, D1PreparedStatement, D1Result, send::SendFuture, wasm_bindgen::JsValue};

/// The hub's database on D1.
pub struct D1(D1Database);

impl D1 {
    pub fn new(database: D1Database) -> Self {
        Self(database)
    }

    fn prepare(&self, statement: Statement) -> Result<D1PreparedStatement, DbError> {
        let values: Vec<JsValue> = statement
            .params
            .into_iter()
            .map(|value| match value {
                Value::Null => JsValue::NULL,
                // D1 takes no BigInt. Timestamps and flags are far below 2^53.
                Value::Int(value) => JsValue::from_f64(value as f64),
                Value::Text(value) => JsValue::from_str(&value),
            })
            .collect();
        self.0.prepare(statement.sql).bind(&values).map_err(failed)
    }
}

fn failed(error: worker::Error) -> DbError {
    DbError(error.to_string())
}

fn check(result: &D1Result) -> Result<(), DbError> {
    match result.error() {
        Some(error) => Err(DbError(error)),
        None => Ok(()),
    }
}

impl Db for D1 {
    fn query(&self, statement: Statement) -> impl Future<Output = Result<Vec<Row>, DbError>> + Send {
        SendFuture::new(async move {
            let result = self.prepare(statement)?.all().await.map_err(failed)?;
            check(&result)?;
            result.results().map_err(failed)
        })
    }

    fn execute(&self, statements: Vec<Statement>) -> impl Future<Output = Result<Vec<bool>, DbError>> + Send {
        SendFuture::new(async move {
            let prepared = statements.into_iter().map(|s| self.prepare(s)).collect::<Result<_, _>>()?;
            let results = self.0.batch(prepared).await.map_err(failed)?;
            results
                .iter()
                .map(|result| {
                    check(result)?;
                    let changes = result.meta().map_err(failed)?.and_then(|meta| meta.changes);
                    Ok(changes.unwrap_or(0) > 0)
                })
                .collect()
        })
    }
}
