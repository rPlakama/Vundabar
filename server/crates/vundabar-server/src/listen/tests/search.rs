//! Listen search tests: `/api/v1/search?space=listen` returns FTS5-backed
//! track hits with ACL scoping, `@tag` / `!@tag` / `@<Library>` directives and
//! album cover URLs.

use axum::http::StatusCode;
use vundabar_types::ApiKeyScope;

use super::support::*;

fn hits(response: &serde_json::Value) -> Vec<serde_json::Value> {
    response["results"].as_array().cloned().unwrap_or_default()
}

fn hit_titles(response: &serde_json::Value) -> Vec<String> {
    hits(response)
        .iter()
        .filter_map(|hit| hit["title"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn listen_search_returns_tracks_with_metadata_and_acl() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);
    let search = |query: &str| format!("/api/v1/search?space=listen&{query}");

    // --- text query: title match -------------------------------------------
    let morning = admin.get(&search("q=Morning")).await;
    assert_eq!(morning.status, StatusCode::OK, "{}", morning.text());
    let morning = morning.json_value();
    assert_eq!(morning["space"], "listen");
    assert_eq!(
        morning["mode"], "fts",
        "Listen search uses listen_tracks_fts"
    );
    assert_eq!(morning["fallback"], false);
    assert_eq!(morning["query"], "Morning");
    assert_eq!(morning["total"], 1);
    let hit = &hits(&morning)[0];
    assert_eq!(hit["entry_id"], seeded.morning_id);
    assert_eq!(hit["space"], "listen");
    assert_eq!(hit["kind"], "track");
    assert_eq!(hit["title"], TITLE_MORNING);
    assert_eq!(hit["subtitle"], ARTIST_ADA);
    assert_eq!(hit["overview"], ALBUM_DAWN);
    assert_eq!(hit["year"], 2024);
    assert_eq!(hit["library_id"], seeded.music_lib);
    assert_eq!(hit["library_name"], "Music");
    assert_eq!(hit["route"], format!("/listen/track/{}", seeded.morning_id));
    assert_eq!(
        hit["poster_url"],
        format!("/api/v1/listen/artwork/albums/{}/cover", seeded.dawn_id)
    );
    assert!(hit["palette_seed"].as_u64().is_some());
    assert_eq!(hit["matched_tags"], serde_json::json!([]));

    // Artist / album / title/artist cross-field matches.
    let by_artist = admin.get(&search("q=Ada")).await.json_value();
    assert_eq!(
        hit_titles(&by_artist),
        vec![TITLE_CITY, TITLE_EVENING, TITLE_MORNING]
    );
    let by_album = admin.get(&search("q=Dawn")).await.json_value();
    assert_eq!(hit_titles(&by_album), vec![TITLE_EVENING, TITLE_MORNING]);
    let by_album_title = admin.get(&search("q=Night")).await.json_value();
    assert_eq!(hit_titles(&by_album_title), vec![TITLE_CITY]);
    // Album cover URL is only emitted when artwork exists.
    let first = admin.get(&search("q=First+Signal")).await.json_value();
    assert_eq!(hit_titles(&first), vec![TITLE_FIRST]);
    assert!(hits(&first)[0]["poster_url"].is_null());
    // Sibling cover resolves too.
    assert!(
        hits(&by_album_title)[0]["poster_url"]
            .as_str()
            .is_some_and(|url| url.contains("/artwork/albums/"))
    );

    // --- limit clamping ----------------------------------------------------
    let limited = admin.get(&search("q=Ada&limit=1")).await.json_value();
    assert_eq!(hit_titles(&limited), vec![TITLE_CITY]);
    assert_eq!(limited["total"], 1);
    let zero_limit = admin.get(&search("q=Ada&limit=0")).await.json_value();
    assert_eq!(hit_titles(&zero_limit), vec![TITLE_CITY]);

    // --- @tag browsing, !@tag exclusion, combined text + tag ---------------
    let ambient = admin.get(&search("q=%40Ambient")).await.json_value();
    assert_eq!(
        hit_titles(&ambient),
        vec![TITLE_EVENING, TITLE_MORNING],
        "@Ambient matches the mirrored genre tag"
    );
    assert_eq!(ambient["include_tags"], serde_json::json!(["ambient"]));
    assert_eq!(
        hits(&ambient)[0]["matched_tags"],
        serde_json::json!(["ambient"])
    );
    let implicit = admin.get(&search("q=%40late-night")).await.json_value();
    assert_eq!(hit_titles(&implicit), vec![TITLE_CITY]);
    let electronic = admin.get(&search("q=%40electronic")).await.json_value();
    assert_eq!(hit_titles(&electronic), vec![TITLE_CITY]);
    let light_ambient = admin.get(&search("q=Light+%40Ambient")).await.json_value();
    assert_eq!(hit_titles(&light_ambient), vec![TITLE_MORNING]);
    let combined = admin.get(&search("q=Ada+%40Ambient")).await.json_value();
    assert_eq!(
        hit_titles(&combined),
        vec![TITLE_EVENING, TITLE_MORNING],
        "text AND @tag"
    );
    let excluded = admin.get(&search("q=Ada+%21%40Ambient")).await.json_value();
    assert_eq!(
        hit_titles(&excluded),
        vec![TITLE_CITY],
        "!@Ambient excludes the Ambient tracks"
    );
    assert_eq!(excluded["exclude_tags"], serde_json::json!(["ambient"]));
    let excluded_electronic = admin
        .get(&search("q=Ada+%21%40Electronic"))
        .await
        .json_value();
    assert_eq!(
        hit_titles(&excluded_electronic),
        vec![TITLE_EVENING, TITLE_MORNING]
    );

    // --- library directive -------------------------------------------------
    let music_lib = admin.get(&search("q=%40Music")).await.json_value();
    assert_eq!(
        hit_titles(&music_lib),
        vec![TITLE_CITY, TITLE_EVENING, TITLE_FIRST, TITLE_MORNING],
        "@Music browses the accessible Music library"
    );
    let hidden_lib = admin.get(&search("q=%40Hidden")).await.json_value();
    assert_eq!(hit_titles(&hidden_lib), vec![TITLE_SECRET]);

    // --- ACL isolation -----------------------------------------------------
    let member_ada = member.get(&search("q=Ada")).await.json_value();
    assert_eq!(
        hit_titles(&member_ada),
        vec![TITLE_CITY, TITLE_EVENING, TITLE_MORNING]
    );
    let member_secret = member.get(&search("q=Secret")).await.json_value();
    assert!(
        hits(&member_secret).is_empty(),
        "member must not see hidden-library tracks"
    );
    let member_hidden_dir = member.get(&search("q=%40Hidden")).await.json_value();
    assert!(
        hits(&member_hidden_dir).is_empty(),
        "inaccessible library names stay tags and leak nothing"
    );
    let member_hidden_tag = member.get(&search("q=Light+%40Hidden")).await.json_value();
    assert!(hits(&member_hidden_tag).is_empty());
    let admin_secret = admin.get(&search("q=Secret")).await.json_value();
    assert_eq!(hit_titles(&admin_secret), vec![TITLE_SECRET]);

    // Empty query and tag-only excludes return nothing.
    assert!(hits(&admin.get(&search("q=")).await.json_value()).is_empty());
    assert!(hits(&admin.get(&search("q=%21%40Ambient")).await.json_value()).is_empty());

    // --- scope enforcement -------------------------------------------------
    let watch_only_key = seeded
        .app
        .create_key(seeded.member_id, &[ApiKeyScope::ReadWatch])
        .await;
    let forbidden = seeded
        .app
        .client(&watch_only_key)
        .get(&search("q=Ada"))
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    let anonymous = seeded.app.anonymous().get(&search("q=Ada")).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}
