//! Listen catalog API tests: home shelves, library listings/pagination,
//! album/artist/track detail, ACL isolation, cover artwork and Range/HEAD
//! direct streaming.

use axum::http::StatusCode;

use super::support::*;

fn titles(value: &serde_json::Value, pointer: &str, key: &str) -> Vec<String> {
    value
        .pointer(pointer)
        .and_then(|items| items.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get(key).and_then(|value| value.as_str()))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn home_libraries_and_paginated_listings() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);
    let anonymous = seeded.app.anonymous();

    // --- authentication required on every catalog route --------------------
    let mut catalog_paths: Vec<String> = vec![
        "/api/v1/listen/home".to_owned(),
        "/api/v1/listen/libraries".to_owned(),
    ];
    catalog_paths.extend([
        format!("/api/v1/listen/libraries/{}/albums", seeded.music_lib),
        format!("/api/v1/listen/albums/{}", seeded.dawn_id),
        format!("/api/v1/listen/artists/{}", seeded.ada_id),
        format!("/api/v1/listen/tracks/{}", seeded.morning_id),
    ]);
    for path in &catalog_paths {
        let response = anonymous.get(path).await;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED, "path {path}");
    }

    // --- admin home sees both libraries ------------------------------------
    let home = admin.get("/api/v1/listen/home").await;
    assert_eq!(home.status, StatusCode::OK, "{}", home.text());
    let home = home.json_value();
    assert_eq!(titles(&home, "/libraries", "name"), vec!["Hidden", "Music"]);
    assert_eq!(
        titles(&home, "/recent_tracks", "title")[0],
        TITLE_SECRET,
        "newest library scan first"
    );
    assert_eq!(titles(&home, "/recent_albums", "title")[0], ALBUM_HIDDEN);
    assert_eq!(
        home.pointer("/recent_tracks")
            .and_then(|v| v.as_array())
            .map(Vec::len),
        Some(5)
    );
    assert_eq!(
        home.pointer("/recent_albums")
            .and_then(|v| v.as_array())
            .map(Vec::len),
        Some(4)
    );
    assert!(
        home.pointer("/continue_tracks")
            .and_then(|v| v.as_array())
            .is_some_and(Vec::is_empty)
    );

    // --- member home is ACL-scoped -----------------------------------------
    let member_home = member.get("/api/v1/listen/home").await;
    assert_eq!(member_home.status, StatusCode::OK);
    let member_home = member_home.json_value();
    assert_eq!(titles(&member_home, "/libraries", "name"), vec!["Music"]);
    assert_eq!(
        titles(&member_home, "/recent_tracks", "title"),
        vec![TITLE_FIRST, TITLE_CITY, TITLE_EVENING, TITLE_MORNING]
    );
    assert_eq!(
        titles(&member_home, "/recent_albums", "title"),
        vec![ALBUM_FIRST, ALBUM_NIGHT, ALBUM_DAWN]
    );
    assert!(
        !member_home.to_string().contains(TITLE_SECRET),
        "hidden library must not leak into member home"
    );

    // --- libraries ---------------------------------------------------------
    let libraries = admin.get("/api/v1/listen/libraries").await;
    assert_eq!(libraries.status, StatusCode::OK);
    let libraries = libraries.json_value();
    let libs = libraries.as_array().expect("libraries array");
    assert_eq!(libs.len(), 2);
    let music = libs
        .iter()
        .find(|lib| lib.get("name").and_then(|v| v.as_str()) == Some("Music"))
        .expect("Music library");
    assert_eq!(music.get("space").and_then(|v| v.as_str()), Some("listen"));
    assert_eq!(music.get("kind").and_then(|v| v.as_str()), Some("music"));
    assert_eq!(music.get("entry_count").and_then(|v| v.as_i64()), Some(4));
    let member_libraries = member.get("/api/v1/listen/libraries").await;
    assert_eq!(member_libraries.status, StatusCode::OK);
    assert_eq!(
        member_libraries.json_value().as_array().map(Vec::len),
        Some(1)
    );

    // --- albums listing: default sort, cursor pagination -------------------
    let page1 = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/albums?limit=2",
            seeded.music_lib
        ))
        .await;
    assert_eq!(page1.status, StatusCode::OK, "{}", page1.text());
    let page1 = page1.json_value();
    assert_eq!(
        titles(&page1, "/items", "title"),
        vec![ALBUM_DAWN, ALBUM_FIRST]
    );
    assert_eq!(page1["page"]["limit"], 2);
    assert_eq!(page1["page"]["total"], 3);
    assert_eq!(page1["library"]["name"], "Music");
    let cursor = page1["next_cursor"]
        .as_str()
        .expect("next cursor")
        .to_owned();
    assert_eq!(page1["page"]["next_cursor"].as_str(), Some(cursor.as_str()));
    let page2 = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/albums?limit=2&cursor={cursor}",
            seeded.music_lib
        ))
        .await;
    let page2 = page2.json_value();
    assert_eq!(titles(&page2, "/items", "title"), vec![ALBUM_NIGHT]);
    assert!(page2["next_cursor"].is_null());
    assert!(page2["page"]["next_cursor"].is_null());

    // `sort=added` (desc, id desc) and `sort=year`.
    let added = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/albums?sort=added&limit=10",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&added, "/items", "title"),
        vec![ALBUM_FIRST, ALBUM_NIGHT, ALBUM_DAWN]
    );
    let by_year = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/albums?sort=year&limit=10",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&by_year, "/items", "title"),
        vec![ALBUM_DAWN, ALBUM_NIGHT, ALBUM_FIRST],
        "default year order is descending"
    );
    let filtered = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/albums?q=ada&genre=ambient",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(titles(&filtered, "/items", "title"), vec![ALBUM_DAWN]);
    let bad_sort = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/albums?sort=bogus",
            seeded.music_lib
        ))
        .await;
    assert_eq!(bad_sort.status, StatusCode::UNPROCESSABLE_ENTITY);
    let bad_cursor = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/albums?cursor=not-a-cursor",
            seeded.music_lib
        ))
        .await;
    assert_eq!(bad_cursor.status, StatusCode::UNPROCESSABLE_ENTITY);

    // --- tracks listing: default sort, cursor, filters ---------------------
    let tracks1 = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?limit=2",
            seeded.music_lib
        ))
        .await;
    assert_eq!(tracks1.status, StatusCode::OK, "{}", tracks1.text());
    let tracks1 = tracks1.json_value();
    assert_eq!(
        titles(&tracks1, "/items", "title"),
        vec![TITLE_CITY, TITLE_EVENING]
    );
    assert_eq!(tracks1["page"]["total"], 4);
    let track_cursor = tracks1["next_cursor"].as_str().expect("track cursor");
    let tracks2 = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?limit=2&cursor={track_cursor}",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&tracks2, "/items", "title"),
        vec![TITLE_FIRST, TITLE_MORNING]
    );
    assert!(tracks2["next_cursor"].is_null());

    let by_duration = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?sort=duration&order=asc",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&by_duration, "/items", "title"),
        vec![TITLE_FIRST, TITLE_CITY, TITLE_MORNING, TITLE_EVENING]
    );
    let by_artist = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?sort=artist",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&by_artist, "/items", "title"),
        vec![TITLE_CITY, TITLE_EVENING, TITLE_MORNING, TITLE_FIRST]
    );
    let by_added = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?sort=added",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&by_added, "/items", "title"),
        vec![TITLE_FIRST, TITLE_CITY, TITLE_EVENING, TITLE_MORNING]
    );

    let by_q = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?q=night",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(titles(&by_q, "/items", "title"), vec![TITLE_CITY]);
    assert_eq!(by_q["page"]["total"], 1);
    let by_artist_q = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?q=ADA",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&by_artist_q, "/items", "title"),
        vec![TITLE_CITY, TITLE_EVENING, TITLE_MORNING]
    );
    let by_genre = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?genre=ambient",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&by_genre, "/items", "title"),
        vec![TITLE_EVENING, TITLE_MORNING]
    );
    let by_album = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?album_id={}",
            seeded.music_lib, seeded.dawn_id
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&by_album, "/items", "title"),
        vec![TITLE_EVENING, TITLE_MORNING]
    );
    let unliked = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?liked=true",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(unliked["page"]["total"], 0);

    // Card shape: audio file id + stream URL + album cover URL + liked flag.
    let morning = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?q=morning",
            seeded.music_lib
        ))
        .await
        .json_value();
    let card = &morning["items"][0];
    assert_eq!(card["id"], seeded.morning_id);
    assert_eq!(card["artist_name"], ARTIST_ADA);
    assert_eq!(card["album_id"], seeded.dawn_id);
    assert_eq!(card["album_title"], ALBUM_DAWN);
    assert_eq!(card["duration_ms"], 180_000);
    assert_eq!(card["track_no"], 1);
    assert_eq!(card["disc_no"], 1);
    assert_eq!(card["library_id"], seeded.music_lib);
    assert_eq!(card["liked"], false);
    assert_eq!(card["audio_file_id"], seeded.morning_audio_id);
    assert_eq!(
        card["stream_url"],
        format!("/api/v1/listen/stream/direct/{}", seeded.morning_audio_id)
    );
    assert_eq!(
        card["cover_url"],
        format!("/api/v1/listen/artwork/albums/{}/cover", seeded.dawn_id)
    );
    assert!(card["palette_seed"].as_u64().is_some());
}

#[tokio::test]
async fn album_artist_and_track_details() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);

    // --- album detail ------------------------------------------------------
    let album = admin
        .get(&format!("/api/v1/listen/albums/{}", seeded.dawn_id))
        .await;
    assert_eq!(album.status, StatusCode::OK, "{}", album.text());
    // A member with a grant for the Music library sees the same album.
    let member_album = member
        .get(&format!("/api/v1/listen/albums/{}", seeded.dawn_id))
        .await;
    assert_eq!(member_album.status, StatusCode::OK);
    assert_eq!(member_album.json_value()["album"]["title"], ALBUM_DAWN);
    let album = album.json_value();
    assert_eq!(album["album"]["id"], seeded.dawn_id);
    assert_eq!(album["album"]["title"], ALBUM_DAWN);
    assert_eq!(album["album"]["artist_name"], ARTIST_ADA);
    assert_eq!(album["album"]["artist_id"], seeded.ada_id);
    assert_eq!(album["album"]["year"], 2024);
    assert_eq!(album["album"]["track_count"], 2);
    assert_eq!(album["album"]["duration_ms"], 380_000);
    assert_eq!(album["album"]["library_id"], seeded.music_lib);
    assert_eq!(
        album["album"]["cover_url"],
        format!("/api/v1/listen/artwork/albums/{}/cover", seeded.dawn_id)
    );
    assert!(album["album"]["palette_seed"].is_number());
    assert_eq!(
        titles(&album, "/tracks", "title"),
        vec![TITLE_MORNING, TITLE_EVENING],
        "disc/track order"
    );
    assert_eq!(album["tracks"][0]["track_no"], 1);
    assert_eq!(album["tracks"][1]["track_no"], 2);
    assert!(album["palette"].is_object(), "cached M3 palette included");
    assert!(album["palette"]["seed_argb"].is_number());

    let first_album = admin
        .get(&format!("/api/v1/listen/albums/{}", seeded.first_id))
        .await
        .json_value();
    assert!(first_album["album"]["cover_url"].is_null());
    assert!(first_album["palette"].is_null());
    assert_eq!(titles(&first_album, "/tracks", "title"), vec![TITLE_FIRST]);

    // --- artist detail -----------------------------------------------------
    let artist = admin
        .get(&format!("/api/v1/listen/artists/{}", seeded.ada_id))
        .await;
    assert_eq!(artist.status, StatusCode::OK, "{}", artist.text());
    let artist = artist.json_value();
    assert_eq!(artist["artist"]["id"], seeded.ada_id);
    assert_eq!(artist["artist"]["name"], ARTIST_ADA);
    assert_eq!(artist["artist"]["album_count"], 2);
    assert_eq!(artist["artist"]["track_count"], 3);
    assert!(artist["artist"]["cover_url"].is_string());
    assert!(artist["artist"]["palette_seed"].is_number());
    assert_eq!(
        titles(&artist, "/albums", "title"),
        vec![ALBUM_NIGHT, ALBUM_DAWN],
        "albums ordered by year asc"
    );
    assert_eq!(
        titles(&artist, "/tracks", "title"),
        vec![TITLE_CITY, TITLE_MORNING, TITLE_EVENING],
        "tracks ordered by album year/disc/track"
    );
    assert!(artist["palette"].is_object());

    let beta = admin
        .get(&format!("/api/v1/listen/artists/{}", seeded.beta_id))
        .await
        .json_value();
    assert_eq!(beta["artist"]["album_count"], 1);
    assert_eq!(beta["artist"]["track_count"], 1);
    assert!(beta["artist"]["cover_url"].is_null());
    assert_eq!(titles(&beta, "/albums", "title"), vec![ALBUM_FIRST]);
    assert_eq!(titles(&beta, "/tracks", "title"), vec![TITLE_FIRST]);

    // --- track detail ------------------------------------------------------
    let track = admin
        .get(&format!("/api/v1/listen/tracks/{}", seeded.morning_id))
        .await;
    assert_eq!(track.status, StatusCode::OK, "{}", track.text());
    let track = track.json_value();
    assert_eq!(track["track"]["id"], seeded.morning_id);
    assert_eq!(track["track"]["title"], TITLE_MORNING);
    assert_eq!(track["track"]["artist_id"], seeded.ada_id);
    assert_eq!(track["track"]["artist_name"], ARTIST_ADA);
    assert_eq!(track["track"]["album_title"], ALBUM_DAWN);
    assert_eq!(track["track"]["liked"], false);
    assert_eq!(track["audio"]["id"], seeded.morning_audio_id);
    assert_eq!(track["audio"]["container"], "flac");
    assert_eq!(track["audio"]["codec"], "flac");
    assert_eq!(track["audio"]["sample_rate"], 44_100);
    assert_eq!(track["audio"]["channels"], 2);
    assert_eq!(track["audio"]["bits_per_sample"], 16);
    assert_eq!(track["audio"]["duration_ms"], 180_000);
    assert_eq!(track["audio"]["is_lossless"], true);
    assert_eq!(track["audio"]["has_embedded_cover"], true);
    assert!(track["audio"]["bit_rate"].as_i64().is_some_and(|v| v > 0));
    assert_eq!(
        track["audio"]["stream_url"],
        format!("/api/v1/listen/stream/direct/{}", seeded.morning_audio_id)
    );
    assert_eq!(track["genres"], serde_json::json!([GENRE_AMBIENT]));
    assert!(track["progress"].is_null());
    assert_eq!(track["play_count"], 0);
    assert!(track["last_played_at"].is_null());
    assert!(track["palette"].is_object());

    let city = admin
        .get(&format!("/api/v1/listen/tracks/{}", seeded.city_id))
        .await
        .json_value();
    assert_eq!(city["genres"], serde_json::json!([GENRE_ELECTRONIC]));
    assert_eq!(city["audio"]["has_embedded_cover"], false);
    assert_eq!(
        city["track"]["cover_url"],
        format!("/api/v1/listen/artwork/albums/{}/cover", seeded.night_id),
        "sibling cover.png becomes the album cover"
    );
}

#[tokio::test]
async fn browse_artists_facets_album_likes_and_download() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);
    let anonymous = seeded.app.anonymous();

    // Update album overview/label & artist bio so detail DTOs surface them.
    sqlx::query(
        "UPDATE listen_albums SET overview = ?1, label = ?2, release_type = ?3 WHERE id = ?4",
    )
    .bind("Debut ambient record.")
    .bind("Dawn Records")
    .bind("Album")
    .bind(seeded.dawn_id)
    .execute(seeded.app.state.db.library())
    .await
    .expect("update album meta");
    sqlx::query("UPDATE listen_artists SET bio = ?1, disambiguation = ?2 WHERE id = ?3")
        .bind("Composer based in Lisbon.")
        .bind("electronic duo")
        .bind(seeded.ada_id)
        .execute(seeded.app.state.db.library())
        .await
        .expect("update artist meta");

    // Auth and ACL enforced on browse endpoints.
    for suffix in ["artists", "genres", "years"] {
        let anon_res = anonymous
            .get(&format!(
                "/api/v1/listen/libraries/{}/{suffix}",
                seeded.music_lib
            ))
            .await;
        assert_eq!(anon_res.status, StatusCode::UNAUTHORIZED);
        let forbidden = member
            .get(&format!(
                "/api/v1/listen/libraries/{}/{suffix}",
                seeded.hidden_lib
            ))
            .await;
        assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    }

    // Artists keyset pagination.
    let artists_p1 = member
        .get(&format!(
            "/api/v1/listen/libraries/{}/artists?limit=1",
            seeded.music_lib
        ))
        .await;
    assert_eq!(artists_p1.status, StatusCode::OK, "{}", artists_p1.text());
    let artists_p1 = artists_p1.json_value();
    assert_eq!(artists_p1["page"]["total"], 2);
    let cursor = artists_p1["next_cursor"].as_str().expect("next cursor");
    let artists_p2 = member
        .get(&format!(
            "/api/v1/listen/libraries/{}/artists?limit=1&cursor={cursor}",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert!(artists_p2["next_cursor"].is_null());
    assert_ne!(artists_p1["items"][0]["id"], artists_p2["items"][0]["id"]);

    // Genres and years facets.
    let genres = member
        .get(&format!(
            "/api/v1/listen/libraries/{}/genres",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(
        titles(&genres, "/items", "value"),
        vec![GENRE_AMBIENT, GENRE_ELECTRONIC, "Rock"]
    );
    let years = member
        .get(&format!(
            "/api/v1/listen/libraries/{}/years",
            seeded.music_lib
        ))
        .await
        .json_value();
    let year_vals = titles(&years, "/items", "value");
    assert!(!year_vals.is_empty());
    let first_year: i32 = year_vals[0].parse().expect("year int");
    let tracks_by_year = member
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?year={first_year}",
            seeded.music_lib
        ))
        .await;
    assert_eq!(tracks_by_year.status, StatusCode::OK);
    assert!(
        tracks_by_year.json_value()["items"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );

    // Album favorite toggle persists without colliding with track likes.
    let like_res = member
        .post(
            &format!("/api/v1/listen/albums/{}/like", seeded.dawn_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    assert_eq!(like_res.status, StatusCode::OK, "{}", like_res.text());
    let album_detail = member
        .get(&format!("/api/v1/listen/albums/{}", seeded.dawn_id))
        .await
        .json_value();
    assert_eq!(album_detail["liked"], true);
    assert_eq!(album_detail["overview"], "Debut ambient record.");
    assert_eq!(album_detail["label"], "Dawn Records");
    assert_eq!(album_detail["release_type"], "Album");
    assert_eq!(album_detail["genres"], serde_json::json!([GENRE_AMBIENT]));
    let track_likes = member.get("/api/v1/listen/likes").await.json_value();
    assert!(
        track_likes["items"].as_array().is_some_and(Vec::is_empty),
        "album like must not collide with track likes"
    );
    let unlike_res = member
        .post(
            &format!("/api/v1/listen/albums/{}/like", seeded.dawn_id),
            Some(serde_json::json!({ "liked": false })),
        )
        .await;
    assert_eq!(unlike_res.status, StatusCode::OK);
    let album_after = admin
        .get(&format!("/api/v1/listen/albums/{}", seeded.dawn_id))
        .await
        .json_value();
    assert_eq!(album_after["liked"], false);

    // Artist detail surfaces bio, disambiguation, and genres.
    let artist_detail = member
        .get(&format!("/api/v1/listen/artists/{}", seeded.ada_id))
        .await
        .json_value();
    assert_eq!(artist_detail["bio"], "Composer based in Lisbon.");
    assert_eq!(artist_detail["disambiguation"], "electronic duo");
    assert!(
        artist_detail["genres"]
            .as_array()
            .is_some_and(|g| !g.is_empty())
    );

    // Download disposition header on direct stream.
    let dl_res = member
        .get(&format!(
            "/api/v1/listen/stream/direct/{}?download=1",
            seeded.morning_audio_id
        ))
        .await;
    assert_eq!(dl_res.status, StatusCode::OK);
    let disp = dl_res
        .headers
        .get(axum::http::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        disp.starts_with("attachment; filename="),
        "unexpected content-disposition: {disp}"
    );
}
