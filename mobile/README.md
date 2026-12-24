# Vundabar Mobile Client

Native Android (Jetpack Compose / Material Design 3) client maintaining near 1:1 parity with the Web Shell (`/web`) over the shared `/api/v1/*` HTTP/JSON + SSE API.

## Planned Structure

- `app/` — Android Gradle module (Hilt DI, Compose M3 UI, Watch & Read Spaces, offline sync, Android Keystore credentials)
- `rust-core/` — Optional native Rust JNI helper library (cache, HTTP, format/parser helpers)
