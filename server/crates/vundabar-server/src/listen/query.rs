//! Small positional-bind query builder for Listen catalog listings.
//!
//! SQLite cannot bind a variable-length `IN (...)` list or optional predicates
//! with static SQL, so listings assemble SQL from trusted static fragments plus
//! positional `?` placeholders. Every user-provided value (library id, search
//! term, genre, year, cursor key, limit) is **always** bound, never
//! interpolated.

/// One owned SQL bind value.
#[derive(Debug, Clone)]
pub(crate) enum Bind {
    Int(i64),
    Text(String),
}

/// Accumulates trusted static `WHERE` clauses and their positional binds.
#[derive(Debug, Default)]
pub(crate) struct FilterBuilder {
    clauses: Vec<String>,
    binds: Vec<Bind>,
}

impl FilterBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Append a trusted clause template (with `?` placeholders) and its binds.
    pub(crate) fn clause(&mut self, sql: &str, binds: impl IntoIterator<Item = Bind>) {
        self.clauses.push(sql.to_owned());
        self.binds.extend(binds);
    }

    /// `AND`-joined clauses (`"1 = 1"` when empty).
    pub(crate) fn where_sql(&self) -> String {
        if self.clauses.is_empty() {
            "1 = 1".to_owned()
        } else {
            self.clauses.join(" AND ")
        }
    }

    /// Turn `base_sql` + these binds into an executable owned query.
    ///
    /// `pre` binds belong to placeholders that appear *before* the `WHERE`
    /// clauses (e.g. a `JOIN (SELECT ... WHERE account_id = ?)` subquery) and
    /// are applied first; `trailing` binds (e.g. `LIMIT`/`OFFSET`) are applied
    /// last. Order matches the positional `?` placeholders in the final SQL.
    pub(crate) fn build_query(
        &self,
        base_sql: String,
        pre: &[Bind],
        trailing: &[Bind],
    ) -> sqlx::query::Query<'static, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
        let mut query = sqlx::query::<sqlx::Sqlite>(sqlx::AssertSqlSafe(base_sql));
        for bind in pre.iter().chain(self.binds.iter()).chain(trailing.iter()) {
            query = match bind {
                Bind::Int(value) => query.bind(*value),
                Bind::Text(value) => query.bind(value.clone()),
            };
        }
        query
    }
}

/// `lower(col)` literal substring match (`instr`, no LIKE wildcard escaping
/// needed). Callers bind the lowercased term once per column via [`Bind::Text`].
pub(crate) fn contains_clause(columns: &[&str]) -> String {
    let parts: Vec<String> = columns
        .iter()
        .map(|column| format!("instr(lower(coalesce({column}, '')), lower(?)) > 0"))
        .collect();
    format!("({})", parts.join(" OR "))
}

/// Push one [`Bind::Text`] per column for [`contains_clause`].
pub(crate) fn contains_binds(columns: &[&str], term: &str) -> Vec<Bind> {
    columns
        .iter()
        .map(|_| Bind::Text(term.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_sql_joins_clauses_and_keeps_bind_order() {
        let mut filters = FilterBuilder::new();
        filters.clause("a.library_id = ?", [Bind::Int(3)]);
        let columns = ["a.title", "ar.name"];
        filters.clause(&contains_clause(&columns), contains_binds(&columns, "Dawn"));
        assert_eq!(
            filters.where_sql(),
            "a.library_id = ? AND (instr(lower(coalesce(a.title, '')), lower(?)) > 0 OR instr(lower(coalesce(ar.name, '')), lower(?)) > 0)"
        );
        assert_eq!(filters.binds.len(), 3);
    }

    #[test]
    fn empty_filters_are_tautology() {
        assert_eq!(FilterBuilder::new().where_sql(), "1 = 1");
    }
}
