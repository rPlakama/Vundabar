//! Small dynamic-SQL builder shared by the FTS5 fallback (`fts.rs`).
//!
//! SQLite cannot bind a variable-length `IN (...)` list or optional predicates
//! with static SQL, so the fallback assembles SQL strings from trusted static
//! fragments plus numbered bind placeholders (`?1`, `?2`, ...). User-provided
//! values (tokens, tag names, library ids, limits) are **always** bound, never
//! interpolated.

/// One owned SQL bind value, so a built query can outlive local temporaries.
pub(crate) enum SqlBind {
    Int(i64),
    Text(String),
}

/// Dynamic SQL accumulator; `into_query` applies the binds in placeholder
/// order (`?1` first) to an owned SQL string.
#[derive(Default)]
pub(crate) struct SqlBuilder {
    sql: String,
    binds: Vec<SqlBind>,
}

impl SqlBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Append a trusted static SQL fragment.
    pub(crate) fn push(&mut self, fragment: &str) {
        self.sql.push_str(fragment);
    }

    /// Bind an integer and return its placeholder (`?N`).
    pub(crate) fn bind_int(&mut self, value: i64) -> String {
        self.binds.push(SqlBind::Int(value));
        format!("?{}", self.binds.len())
    }

    /// Bind a list of integers and return a comma-separated placeholder list.
    pub(crate) fn bind_int_list(&mut self, values: &[i64]) -> String {
        let mut placeholders = Vec::with_capacity(values.len());
        for value in values {
            placeholders.push(self.bind_int(*value));
        }
        placeholders.join(", ")
    }

    /// Bind an owned text value and return its placeholder (`?N`).
    pub(crate) fn bind_text(&mut self, value: impl Into<String>) -> String {
        self.binds.push(SqlBind::Text(value.into()));
        format!("?{}", self.binds.len())
    }

    /// Build the executable query; all values are owned, so the query is
    /// `'static` and independent of this builder.
    pub(crate) fn into_query(
        self,
    ) -> sqlx::query::Query<'static, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
        let mut query = sqlx::query::<sqlx::Sqlite>(sqlx::AssertSqlSafe(self.sql));
        for bind in self.binds {
            query = match bind {
                SqlBind::Int(value) => query.bind(value),
                SqlBind::Text(value) => query.bind(value),
            };
        }
        query
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_follow_bind_order_and_numbers() {
        let mut sql = SqlBuilder::new();
        sql.push("WHERE a IN (");
        let list = sql.bind_int_list(&[7, 8]);
        sql.push(&list);
        sql.push(") AND b = ");
        let text = sql.bind_text("frieren");
        sql.push(&text);
        assert_eq!(sql.sql, "WHERE a IN (?1, ?2) AND b = ?3");
        assert!(matches!(
            sql.binds.as_slice(),
            [SqlBind::Int(7), SqlBind::Int(8), SqlBind::Text(_)]
        ));
    }
}
