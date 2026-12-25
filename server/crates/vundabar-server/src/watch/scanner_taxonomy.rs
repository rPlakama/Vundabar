//! Taxonomy persistence for scanned Watch items: genres, tags, studios and
//! people (cast/crew) + orphan cleanup after pruning.

use sqlx::Row;
use vundabar_metadata::nfo::NfoData;

use crate::error::AppResult;
use crate::state::AppState;

/// One resolved person credit (actor / director / writer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPerson {
    pub name: String,
    pub role: &'static str,
    pub character: String,
    pub ordering: i64,
}

/// Map NFO `<actor>`, `<director>` and `<credits>` entries to item people.
///
/// * actors → role `actor`, character = `<role>` (optional)
/// * directors → role `director`
/// * credits (writers) → role `writer`
///
/// Names are trimmed, empty names dropped and duplicates collapsed.
#[must_use]
pub fn people_from_nfo(nfo: &NfoData) -> Vec<ResolvedPerson> {
    let mut out: Vec<ResolvedPerson> = Vec::new();
    let mut push = |name: &str, role: &'static str, character: String| {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if out.iter().any(|p| {
            p.name.eq_ignore_ascii_case(name) && p.role == role && p.character == character
        }) {
            return;
        }
        let ordering = out.len() as i64;
        out.push(ResolvedPerson {
            name: name.to_owned(),
            role,
            character: character.trim().to_owned(),
            ordering,
        });
    };
    for actor in &nfo.actors {
        push(&actor.name, "actor", actor.role.clone().unwrap_or_default());
    }
    for director in &nfo.directors {
        push(director, "director", String::new());
    }
    for writer in &nfo.credits {
        push(writer, "writer", String::new());
    }
    out
}

/// Merge people lists: episode NFO people win; series NFO people are the
/// fallback when the episode NFO has none.
#[must_use]
pub fn prefer_people(
    primary: Vec<ResolvedPerson>,
    fallback: Vec<ResolvedPerson>,
) -> Vec<ResolvedPerson> {
    if primary.is_empty() {
        fallback
    } else {
        primary
    }
}

fn normalize_names(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
        {
            out.push(name.to_owned());
        }
    }
    out
}

/// Replace one item's genre/tag/studio/person links inside an active connection/transaction.
/// When `preserve_when_empty` is `true` (rescanning an existing item), a
/// taxonomy table is only replaced if the scan actually supplied non-empty
/// entries for it — preventing scans from wiping externally identified genres.
pub async fn replace_item_taxonomy(
    conn: &mut sqlx::SqliteConnection,
    item_id: i64,
    genres: &[String],
    tags: &[String],
    studios: &[String],
    people: &[ResolvedPerson],
    preserve_when_empty: bool,
) -> AppResult<()> {
    let norm_genres = normalize_names(genres);
    let norm_tags = normalize_names(tags);
    let norm_studios = normalize_names(studios);

    let replace_genres = !preserve_when_empty || !norm_genres.is_empty();
    let replace_tags = !preserve_when_empty || !norm_tags.is_empty();
    let replace_studios = !preserve_when_empty || !norm_studios.is_empty();
    let replace_people = !preserve_when_empty || !people.is_empty();

    for (should_replace, table) in [
        (replace_genres, "watch_item_genres"),
        (replace_tags, "watch_item_tags"),
        (replace_studios, "watch_item_studios"),
        (replace_people, "watch_item_people"),
    ] {
        if !should_replace {
            continue;
        }
        let sql = format!("DELETE FROM {table} WHERE item_id = ?1");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(item_id)
            .execute(&mut *conn)
            .await?;
    }
    if replace_genres {
        for name in norm_genres {
            let genre_id: i64 = sqlx::query_scalar(
                "INSERT INTO watch_genres (name) VALUES (?1)
                 ON CONFLICT(name) DO UPDATE SET name = excluded.name
                 RETURNING id",
            )
            .bind(&name)
            .fetch_one(&mut *conn)
            .await?;
            sqlx::query(
                "INSERT OR IGNORE INTO watch_item_genres (item_id, genre_id) VALUES (?1, ?2)",
            )
            .bind(item_id)
            .bind(genre_id)
            .execute(&mut *conn)
            .await?;
        }
    }
    if replace_tags {
        for name in norm_tags {
            let tag_id: i64 = sqlx::query_scalar(
                "INSERT INTO watch_tags (name) VALUES (?1)
                 ON CONFLICT(name) DO UPDATE SET name = excluded.name
                 RETURNING id",
            )
            .bind(&name)
            .fetch_one(&mut *conn)
            .await?;
            sqlx::query("INSERT OR IGNORE INTO watch_item_tags (item_id, tag_id) VALUES (?1, ?2)")
                .bind(item_id)
                .bind(tag_id)
                .execute(&mut *conn)
                .await?;
        }
    }
    if replace_studios {
        for name in norm_studios {
            let studio_id: i64 = sqlx::query_scalar(
                "INSERT INTO watch_studios (name) VALUES (?1)
                 ON CONFLICT(name) DO UPDATE SET name = excluded.name
                 RETURNING id",
            )
            .bind(&name)
            .fetch_one(&mut *conn)
            .await?;
            sqlx::query(
                "INSERT OR IGNORE INTO watch_item_studios (item_id, studio_id) VALUES (?1, ?2)",
            )
            .bind(item_id)
            .bind(studio_id)
            .execute(&mut *conn)
            .await?;
        }
    }
    if replace_people {
        for person in people {
            let name = person.name.trim();
            if name.is_empty() {
                continue;
            }
            let person_id: i64 = sqlx::query_scalar(
                "INSERT INTO watch_people (name) VALUES (?1)
                 ON CONFLICT(name) DO UPDATE SET name = excluded.name
                 RETURNING id",
            )
            .bind(name)
            .fetch_one(&mut *conn)
            .await?;
            sqlx::query(
                "INSERT OR IGNORE INTO watch_item_people (item_id, person_id, role, character, ordering)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .bind(item_id)
            .bind(person_id)
            .bind(person.role)
            .bind(&person.character)
            .bind(person.ordering)
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

/// Delete taxonomy names no item references any more (after a prune).
pub async fn cleanup_orphan_taxonomy(state: &AppState) -> AppResult<()> {
    let pool = state.db.library();
    for (parent, link, link_fk) in [
        ("watch_genres", "watch_item_genres", "genre_id"),
        ("watch_tags", "watch_item_tags", "tag_id"),
        ("watch_studios", "watch_item_studios", "studio_id"),
        ("watch_people", "watch_item_people", "person_id"),
    ] {
        let sql = format!(
            "DELETE FROM {parent} WHERE NOT EXISTS (SELECT 1 FROM {link} l WHERE l.{link_fk} = {parent}.id)"
        );
        sqlx::query(sqlx::AssertSqlSafe(sql)).execute(pool).await?;
    }
    Ok(())
}

/// Count rows of a taxonomy table (tests / diagnostics helper).
pub async fn count_rows(state: &AppState, table: &str) -> AppResult<i64> {
    let allowed = matches!(
        table,
        "watch_genres" | "watch_tags" | "watch_studios" | "watch_people"
    );
    if !allowed {
        return Ok(0);
    }
    let sql = format!("SELECT count(*) AS c FROM {table}");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_one(state.db.library())
        .await?;
    Ok(row.try_get("c")?)
}
