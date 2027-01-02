//! Subsonic bridge tests: API-key authentication transports + rejections,
//! envelope shape, catalog endpoints, ACL scoping, Range streaming, scrobbling
//! and cover art.

use axum::http::StatusCode;
use vundabar_types::ApiKeyScope;

use super::support::*;

pub(super) fn envelope(response: &TestResponse) -> serde_json::Value {
    response.json_value()["subsonic-response"].clone()
}

pub(super) fn ok_status(response: &TestResponse) -> serde_json::Value {
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let body = envelope(response);
    assert_eq!(
        body.get("status").and_then(|v| v.as_str()),
        Some("ok"),
        "expected ok envelope: {}",
        response.text()
    );
    body
}

pub(super) fn failed(response: &TestResponse) -> serde_json::Value {
    assert_eq!(
        response.status,
        StatusCode::OK,
        "Subsonic errors are HTTP 200 envelopes: {}",
        response.text()
    );
    let body = envelope(response);
    assert_eq!(
        body.get("status").and_then(|v| v.as_str()),
        Some("failed"),
        "expected failed envelope: {}",
        response.text()
    );
    assert_eq!(body["version"], "1.16.1");
    body
}

pub(super) fn error_code(body: &serde_json::Value) -> u64 {
    body.pointer("/error/code")
        .and_then(|v| v.as_u64())
        .unwrap_or(u64::MAX)
}

fn hex_encode(value: &str) -> String {
    value.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn album_names(body: &serde_json::Value) -> Vec<String> {
    body.pointer("/albumList2/album")
        .and_then(|v| v.as_array())
        .map(|albums| {
            albums
                .iter()
                .filter_map(|album| album["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn subsonic_auth_transports_and_envelope() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let anonymous = seeded.app.anonymous();
    let key = seeded.admin_key.as_str();

    // --- unauthenticated ping => failed envelope code 40 --------------------
    let unauth = anonymous.get("/rest/ping").await;
    let body = failed(&unauth);
    assert_eq!(error_code(&body), 40);
    assert_eq!(body["type"], "vundabar");

    // --- Bearer API key ----------------------------------------------------
    let bearer = ok_status(&admin.get("/rest/ping").await);
    assert_eq!(bearer["version"], "1.16.1");
    assert_eq!(bearer["type"], "vundabar");
    assert!(bearer["serverVersion"].as_str().is_some());

    // --- `u` + `p` (plain API key as Subsonic password) --------------------
    let password = ok_status(
        &anonymous
            .get(&format!("/rest/ping?u=admin&p={key}&v=1.16.1&c=test"))
            .await,
    );
    assert_eq!(password["status"], "ok");
    // `p=enc:<hex>` password encoding.
    let encoded = ok_status(
        &anonymous
            .get(&format!(
                "/rest/ping?u=admin&p=enc:{}&v=1.16.1&c=test",
                hex_encode(key)
            ))
            .await,
    );
    assert_eq!(encoded["status"], "ok");
    // Raw API key in `t` (salted token mode with an API key as the token).
    let raw_token = ok_status(
        &anonymous
            .get(&format!(
                "/rest/ping?u=admin&t={key}&s=salty&v=1.16.1&c=test"
            ))
            .await,
    );
    assert_eq!(raw_token["status"], "ok");
    // `apiKey` query parameter.
    let api_key = ok_status(&anonymous.get(&format!("/rest/ping?apiKey={key}")).await);
    assert_eq!(api_key["status"], "ok");
    // Legacy `.view` alias.
    let legacy = ok_status(&admin.get("/rest/ping.view").await);
    assert_eq!(legacy["status"], "ok");

    // --- rejections --------------------------------------------------------
    let wrong_user = failed(
        &anonymous
            .get(&format!("/rest/ping?u=someone-else&p={key}"))
            .await,
    );
    assert_eq!(error_code(&wrong_user), 40);
    let bad_key = failed(&anonymous.get("/rest/ping?apiKey=vnd_not-a-real-key").await);
    assert_eq!(error_code(&bad_key), 40);
    let bad_hex = failed(&anonymous.get("/rest/ping?p=enc:zzzz").await);
    assert_eq!(error_code(&bad_hex), 40);
    // Standard md5 token auth cannot be verified from Argon2 hashes => 41.
    let md5_token = failed(
        &anonymous
            .get("/rest/ping?u=admin&t=0123456789abcdef0123456789abcdef&s=abc&v=1.16.1&c=test")
            .await,
    );
    assert_eq!(error_code(&md5_token), 41);
    assert!(
        md5_token
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .is_some_and(|message| message.contains("API key"))
    );

    // Cookie sessions are not accepted on /rest (CSRF-safe by design), even
    // though they work on the JSON API.
    let session = seeded.app.login("admin", "admin-pass-123").await;
    assert!(!session.cookies.is_empty(), "login sets a session cookie");
    assert_eq!(
        session.get("/api/v1/listen/home").await.status,
        StatusCode::OK
    );
    let cookie_rejected = session.get("/rest/ping").await;
    let cookie_body = failed(&cookie_rejected);
    assert_eq!(error_code(&cookie_body), 40);

    // --- ping needs valid auth but no Listen scope -------------------------
    let read_watch_key = seeded
        .app
        .create_key(seeded.admin_id, &[ApiKeyScope::ReadWatch])
        .await;
    let watch_only = seeded.app.client(&read_watch_key);
    assert_eq!(
        ok_status(&watch_only.get("/rest/ping").await)["status"],
        "ok"
    );
    let forbidden = failed(&watch_only.get("/rest/getMusicFolders").await);
    assert_eq!(error_code(&forbidden), 50);

    // --- getMusicFolders is ACL-filtered -----------------------------------
    let admin_folders = ok_status(&admin.get("/rest/getMusicFolders").await);
    let folders = admin_folders["musicFolders"]["musicFolder"]
        .as_array()
        .expect("music folders");
    let names: Vec<&str> = folders
        .iter()
        .filter_map(|folder| folder["name"].as_str())
        .collect();
    assert_eq!(names, vec!["Hidden", "Music"]);
    assert_eq!(folders[1]["id"], seeded.music_lib);
    let member = seeded.app.client(&seeded.member_key);
    let member_folders = ok_status(&member.get("/rest/getMusicFolders").await);
    let member_names: Vec<&str> = member_folders["musicFolders"]["musicFolder"]
        .as_array()
        .expect("member folders")
        .iter()
        .filter_map(|folder| folder["name"].as_str())
        .collect();
    assert_eq!(member_names, vec!["Music"]);
}

#[tokio::test]
async fn subsonic_catalog_album_artist_and_list_types() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);
    let key = seeded.admin_key.as_str();
    let mkey = seeded.member_key.as_str();

    // --- newest: admin sees all four; member only the granted library ------
    let admin_newest = ok_status(&admin.get("/rest/getAlbumList2?type=newest&size=10").await);
    assert_eq!(
        album_names(&admin_newest),
        vec![ALBUM_HIDDEN, ALBUM_FIRST, ALBUM_NIGHT, ALBUM_DAWN]
    );
    let member_newest = ok_status(&member.get("/rest/getAlbumList2?type=newest").await);
    assert_eq!(
        album_names(&member_newest),
        vec![ALBUM_FIRST, ALBUM_NIGHT, ALBUM_DAWN]
    );
    let dawn = member_newest["albumList2"]["album"]
        .as_array()
        .expect("albums")
        .iter()
        .find(|album| album["name"] == ALBUM_DAWN)
        .expect("Dawn album")
        .clone();
    assert_eq!(dawn["id"], seeded.dawn_id.to_string());
    assert_eq!(dawn["artist"], ARTIST_ADA);
    assert_eq!(dawn["artistId"], seeded.ada_id.to_string());
    assert_eq!(dawn["coverArt"], format!("al-{}", seeded.dawn_id));
    assert_eq!(dawn["songCount"], 2);
    assert_eq!(dawn["duration"], 380);
    assert_eq!(dawn["year"], 2024);
    assert!(dawn["created"].as_str().is_some_and(|v| !v.is_empty()));
    assert!(!member_newest.to_string().contains(ALBUM_HIDDEN));

    // --- alphabeticalByName / alphabeticalByArtist --------------------------
    let by_name = ok_status(
        &member
            .get("/rest/getAlbumList2?type=alphabeticalByName&size=10")
            .await,
    );
    assert_eq!(
        album_names(&by_name),
        vec![ALBUM_DAWN, ALBUM_FIRST, ALBUM_NIGHT]
    );
    let by_artist = ok_status(
        &member
            .get("/rest/getAlbumList2?type=alphabeticalByArtist&size=10")
            .await,
    );
    assert_eq!(
        album_names(&by_artist),
        vec![ALBUM_DAWN, ALBUM_NIGHT, ALBUM_FIRST]
    );
    let admin_by_artist = ok_status(
        &admin
            .get("/rest/getAlbumList2?type=alphabeticalByArtist&size=10")
            .await,
    );
    assert_eq!(
        album_names(&admin_by_artist),
        vec![ALBUM_DAWN, ALBUM_NIGHT, ALBUM_FIRST, ALBUM_HIDDEN]
    );

    // --- byYear / byGenre / paging / musicFolderId --------------------------
    let by_year = ok_status(
        &member
            .get("/rest/getAlbumList2?type=byYear&fromYear=2024&toYear=2024")
            .await,
    );
    assert_eq!(album_names(&by_year), vec![ALBUM_DAWN]);
    let by_genre = ok_status(
        &member
            .get("/rest/getAlbumList2?type=byGenre&genre=ambient&size=10")
            .await,
    );
    assert_eq!(album_names(&by_genre), vec![ALBUM_DAWN]);
    let by_genre_rock = ok_status(
        &member
            .get("/rest/getAlbumList2?type=byGenre&genre=ROCK&size=10")
            .await,
    );
    assert_eq!(album_names(&by_genre_rock), vec![ALBUM_FIRST]);
    let paged = ok_status(
        &member
            .get("/rest/getAlbumList2?type=alphabeticalByName&size=1&offset=1")
            .await,
    );
    assert_eq!(album_names(&paged), vec![ALBUM_FIRST]);
    let folder_filtered = ok_status(
        &admin
            .get(&format!(
                "/rest/getAlbumList2?type=newest&musicFolderId={}",
                seeded.hidden_lib
            ))
            .await,
    );
    assert_eq!(album_names(&folder_filtered), vec![ALBUM_HIDDEN]);
    let member_hidden_folder = ok_status(
        &member
            .get(&format!(
                "/rest/getAlbumList2?type=newest&musicFolderId={}",
                seeded.hidden_lib
            ))
            .await,
    );
    assert!(
        album_names(&member_hidden_folder).is_empty(),
        "ACL applies even when a musicFolderId is requested"
    );

    // --- getAlbum: album + ordered songs -----------------------------------
    let album = ok_status(
        &member
            .get(&format!("/rest/getAlbum?id={}", seeded.dawn_id))
            .await,
    );
    let album = &album["album"];
    assert_eq!(album["id"], seeded.dawn_id.to_string());
    assert_eq!(album["name"], ALBUM_DAWN);
    assert_eq!(album["artist"], ARTIST_ADA);
    assert_eq!(album["artistId"], seeded.ada_id.to_string());
    assert_eq!(album["coverArt"], format!("al-{}", seeded.dawn_id));
    assert_eq!(album["songCount"], 2);
    assert_eq!(album["duration"], 380);
    assert_eq!(album["year"], 2024);
    let songs = album["song"].as_array().expect("songs");
    assert_eq!(songs.len(), 2);
    let morning = &songs[0];
    assert_eq!(morning["id"], seeded.morning_id.to_string());
    assert_eq!(morning["parent"], seeded.dawn_id.to_string());
    assert_eq!(morning["isDir"], false);
    assert_eq!(morning["title"], TITLE_MORNING);
    assert_eq!(morning["album"], ALBUM_DAWN);
    assert_eq!(morning["artist"], ARTIST_ADA);
    assert_eq!(morning["track"], 1);
    assert_eq!(morning["discNumber"], 1);
    assert_eq!(morning["year"], 2024);
    assert_eq!(morning["genre"], GENRE_AMBIENT);
    assert_eq!(morning["contentType"], "audio/flac");
    assert_eq!(morning["suffix"], "flac");
    assert_eq!(morning["duration"], 180);
    assert!(morning["bitRate"].as_i64().is_some_and(|v| v > 0));
    assert_eq!(morning["type"], "music");
    assert_eq!(morning["mediaType"], "song");
    assert_eq!(morning["playCount"], 0);
    assert_eq!(morning["albumId"], seeded.dawn_id.to_string());
    assert_eq!(morning["artistId"], seeded.ada_id.to_string());
    assert_eq!(morning["coverArt"], format!("al-{}", seeded.dawn_id));
    let path = morning["path"].as_str().expect("song path");
    assert_eq!(path, "Ada/Dawn/01 Morning Light.flac");
    assert!(
        !path.contains(seeded.music_root.to_string_lossy().as_ref()),
        "song path must be library-relative, never the absolute root"
    );
    assert_eq!(
        morning["size"].as_i64(),
        Some(
            std::fs::metadata(&seeded.morning_path)
                .expect("fixture metadata")
                .len() as i64
        )
    );
    assert_eq!(songs[1]["id"], seeded.evening_id.to_string());
    assert_eq!(songs[1]["track"], 2);

    let first_album = ok_status(
        &member
            .get(&format!("/rest/getAlbum?id={}", seeded.first_id))
            .await,
    );
    assert!(first_album["album"].get("coverArt").is_none());
    assert!(first_album["album"]["song"][0].get("coverArt").is_none());
    assert_eq!(first_album["album"]["song"][0]["genre"], GENRE_ROCK);

    // getAlbum errors: hidden library => 50; unknown => 70; missing id => 0.
    let forbidden_album = failed(
        &member
            .get(&format!("/rest/getAlbum?id={}", seeded.hidden_album_id))
            .await,
    );
    assert_eq!(error_code(&forbidden_album), 50);
    let unknown_album = failed(&member.get("/rest/getAlbum?id=999999").await);
    assert_eq!(error_code(&unknown_album), 70);
    let missing_id = failed(&member.get("/rest/getAlbum").await);
    assert_eq!(error_code(&missing_id), 0);

    // --- getArtist: albums ordered by year; representative cover -----------
    let artist = ok_status(
        &admin
            .get(&format!("/rest/getArtist?id={}", seeded.ada_id))
            .await,
    );
    let artist = &artist["artist"];
    assert_eq!(artist["id"], seeded.ada_id.to_string());
    assert_eq!(artist["name"], ARTIST_ADA);
    assert_eq!(artist["albumCount"], 2);
    // First covered album for Ada is Night (2023, sibling cover).
    assert_eq!(artist["coverArt"], format!("al-{}", seeded.night_id));
    let albums = artist["album"].as_array().expect("artist albums");
    let names: Vec<&str> = albums
        .iter()
        .filter_map(|album| album["name"].as_str())
        .collect();
    assert_eq!(names, vec![ALBUM_NIGHT, ALBUM_DAWN]);

    let beta = ok_status(
        &admin
            .get(&format!("/rest/getArtist?id={}", seeded.beta_id))
            .await,
    );
    assert_eq!(beta["artist"]["albumCount"], 1);
    assert!(beta["artist"].get("coverArt").is_none());
    let gamma = ok_status(
        &admin
            .get(&format!("/rest/getArtist?id={}", seeded.gamma_id))
            .await,
    );
    assert_eq!(gamma["artist"]["name"], ARTIST_GAMMA);
    let forbidden_artist = failed(
        &member
            .get(&format!("/rest/getArtist?id={}", seeded.gamma_id))
            .await,
    );
    assert_eq!(error_code(&forbidden_artist), 50);
    let unknown_artist = failed(&member.get("/rest/getArtist?id=999999").await);
    assert_eq!(error_code(&unknown_artist), 70);

    // --- recent / starred / frequent depend on user state ------------------
    // `recent` for admin: no plays yet.
    let admin_recent = ok_status(&admin.get("/rest/getAlbumList2?type=recent").await);
    assert!(album_names(&admin_recent).is_empty());

    // Scrobble: City Lights (Night) at now-120 s, Morning Light (Dawn) at
    // now-60 s => recent order Dawn then Night for the member.
    let now = crate::db::now_ms();
    let first_scrobble = ok_status(
        &member
            .get(&format!(
                "/rest/scrobble?id={}&time={}&submission=true&apiKey={mkey}",
                seeded.city_id,
                now - 120_000
            ))
            .await,
    );
    assert_eq!(first_scrobble["status"], "ok");
    let _ = ok_status(
        &member
            .get(&format!(
                "/rest/scrobble?id={}&time={}&submission=true&apiKey={mkey}",
                seeded.morning_id,
                now - 60_000
            ))
            .await,
    );
    let member_recent = ok_status(&member.get("/rest/getAlbumList2?type=recent").await);
    assert_eq!(
        album_names(&member_recent),
        vec![ALBUM_DAWN, ALBUM_NIGHT],
        "most recently played album first"
    );
    // Second scrobble of City Lights with an older timestamp => Night play
    // count 2 vs Dawn 1 for `frequent`.
    let _ = ok_status(
        &member
            .get(&format!(
                "/rest/scrobble?id={}&time={}&submission=true&apiKey={mkey}",
                seeded.city_id,
                now - 180_000
            ))
            .await,
    );
    let member_frequent = ok_status(&member.get("/rest/getAlbumList2?type=frequent").await);
    assert_eq!(album_names(&member_frequent), vec![ALBUM_NIGHT, ALBUM_DAWN]);

    // Starred: member likes City Lights (Night); admin likes Secret Track.
    let _ = member
        .post(
            &format!("/api/v1/listen/tracks/{}/like", seeded.city_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    let _ = admin
        .post(
            &format!("/api/v1/listen/tracks/{}/like", seeded.secret_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    let member_starred = ok_status(&member.get("/rest/getAlbumList2?type=starred").await);
    assert_eq!(album_names(&member_starred), vec![ALBUM_NIGHT]);
    let admin_starred = ok_status(&admin.get("/rest/getAlbumList2?type=starred").await);
    assert_eq!(album_names(&admin_starred), vec![ALBUM_HIDDEN]);

    // `.view` alias + unknown type falls back to newest.
    let legacy = ok_status(
        &member
            .get(&format!(
                "/rest/getAlbumList2.view?type=newest&apiKey={key}"
            ))
            .await,
    );
    assert_eq!(album_names(&legacy).len(), 3);
    let unknown_type = ok_status(&member.get("/rest/getAlbumList2?type=not-a-real-type").await);
    assert_eq!(
        unknown_type["albumList2"]["album"].as_array().map(Vec::len),
        Some(3)
    );
}
