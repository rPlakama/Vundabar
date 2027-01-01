package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject

// ---------------------------------------------------------------------------
// Auth, accounts, API keys
// ---------------------------------------------------------------------------

@Serializable
enum class AccountRole {
    @SerialName("admin")
    Admin,

    @SerialName("member")
    Member,
}

@Serializable
enum class ApiKeyScope(val wire: String) {
    @SerialName("read:watch")
    ReadWatch("read:watch"),

    @SerialName("read:read")
    ReadRead("read:read"),

    @SerialName("read:listen")
    ReadListen("read:listen"),

    @SerialName("write:progress")
    WriteProgress("write:progress"),

    @SerialName("admin")
    Admin("admin"),
    ;

    companion object {
        val all: List<ApiKeyScope> = listOf(ReadWatch, ReadRead, ReadListen, WriteProgress, Admin)
    }
}

@Serializable
data class AccountDto(
    val id: Long,
    val username: String,
    val role: AccountRole,
    val disabled: Boolean = false,
    @SerialName("created_at")
    val createdAt: Long = 0,
)

@Serializable
data class AuthMeResponse(
    val account: AccountDto,
    @SerialName("csrf_token")
    val csrfToken: String = "",
    val scopes: List<String> = emptyList(),
)

@Serializable
data class AuthStatusResponse(
    @SerialName("needs_setup")
    val needsSetup: Boolean = false,
    val authenticated: Boolean = false,
    val account: AccountDto? = null,
    @SerialName("csrf_token")
    val csrfToken: String? = null,
    val scopes: List<String> = emptyList(),
)

@Serializable
data class SetupRequest(
    val username: String,
    val password: String,
)

@Serializable
data class LoginRequest(
    val username: String,
    val password: String,
)

@Serializable
data class ChangePasswordRequest(
    @SerialName("current_password")
    val currentPassword: String,
    @SerialName("new_password")
    val newPassword: String,
)

@Serializable
data class SessionDto(
    val id: Long,
    @SerialName("account_id")
    val accountId: Long = 0,
    val username: String = "",
    @SerialName("created_at")
    val createdAt: Long = 0,
    @SerialName("expires_at")
    val expiresAt: Long = 0,
    @SerialName("last_seen_at")
    val lastSeenAt: Long? = null,
    @SerialName("user_agent")
    val userAgent: String? = null,
    val current: Boolean = false,
)

@Serializable
data class ApiKeyDto(
    val id: Long,
    val name: String,
    val prefix: String = "",
    val scopes: List<ApiKeyScope> = emptyList(),
    @SerialName("allow_external")
    val allowExternal: Boolean = false,
    @SerialName("created_at")
    val createdAt: Long = 0,
    @SerialName("last_used")
    val lastUsed: Long? = null,
)

@Serializable
data class CreateApiKeyRequest(
    val name: String,
    val scopes: List<ApiKeyScope>,
    @SerialName("allow_external")
    val allowExternal: Boolean = false,
)

@Serializable
data class CreatedApiKeyResponse(
    val key: ApiKeyDto,
    val token: String,
)

@Serializable
data class OkResponse(
    val ok: Boolean = true,
)

@Serializable
data class SignOutAllResponse(
    val revoked: Long = 0,
)

// ---------------------------------------------------------------------------
// Spaces, libraries, collections
// ---------------------------------------------------------------------------

@Serializable
enum class MediaSpace(val wire: String) {
    @SerialName("watch")
    Watch("watch"),

    @SerialName("read")
    Read("read"),

    @SerialName("listen")
    Listen("listen"),
    ;

    val label: String
        get() = when (this) {
            Watch -> "Watch"
            Read -> "Read"
            Listen -> "Listen"
        }
}

@Serializable
enum class LibraryKind(val wire: String) {
    @SerialName("films")
    Films("films"),

    @SerialName("series")
    Series("series"),

    @SerialName("anime")
    Anime("anime"),

    @SerialName("manga")
    Manga("manga"),

    @SerialName("novels")
    Novels("novels"),

    @SerialName("books")
    Books("books"),

    @SerialName("music")
    Music("music"),
    ;

    val space: MediaSpace
        get() = when (this) {
            Films, Series, Anime -> MediaSpace.Watch
            Manga, Novels, Books -> MediaSpace.Read
            Music -> MediaSpace.Listen
        }

    val label: String
        get() = when (this) {
            Films -> "Films"
            Series -> "Series"
            Anime -> "Anime"
            Manga -> "Manga"
            Novels -> "Novels"
            Books -> "Books"
            Music -> "Music"
        }
}

@Serializable
data class LibraryDto(
    val id: Long,
    val name: String,
    val space: MediaSpace,
    val kind: LibraryKind,
    @SerialName("root_path")
    val rootPath: String = "",
    val options: JsonObject = JsonObject(emptyMap()),
    val declarative: Boolean = false,
    @SerialName("created_at")
    val createdAt: Long = 0,
    @SerialName("entry_count")
    val entryCount: Long? = null,
    @SerialName("cover_url")
    val coverUrl: String? = null,
)

@Serializable
data class PageInfo(
    val limit: Int = 0,
    @SerialName("next_cursor")
    val nextCursor: String? = null,
    val total: Long? = null,
)

@Serializable
data class CollectionDto(
    val id: Long,
    val name: String,
    val space: MediaSpace,
    @SerialName("entry_count")
    val entryCount: Long = 0,
    @SerialName("created_at")
    val createdAt: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
)

@Serializable
data class CollectionRef(
    val id: Long,
    val name: String,
)

@Serializable
data class CreateCollectionRequest(
    val space: MediaSpace,
    val name: String,
)

@Serializable
data class CollectionItemsRequest(
    val space: MediaSpace,
    @SerialName("entry_id")
    val entryId: Long,
)

@Serializable
data class CollectionEntryDto(
    @SerialName("entry_id")
    val entryId: Long,
    val space: MediaSpace,
    val title: String,
    val subtitle: String? = null,
    val year: Int? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    val route: String = "",
    @SerialName("added_at")
    val addedAt: Long = 0,
)

@Serializable
data class CollectionDetailDto(
    val collection: CollectionDto,
    val entries: List<CollectionEntryDto> = emptyList(),
)

/** Payload for `POST /api/v1/collections/{id}/items` and the watch helper toggle. */
@Serializable
data class ToggleCollectionRequest(
    val space: MediaSpace? = null,
    @SerialName("entry_id")
    val entryId: Long? = null,
    @SerialName("collection_id")
    val collectionId: Long? = null,
    val add: Boolean? = null,
)

// ---------------------------------------------------------------------------
// Public health / meta / branding
// ---------------------------------------------------------------------------

@Serializable
data class BrandingDto(
    val title: String = "Vundabar",
    val tagline: String = "",
    val accent: String? = null,
)

@Serializable
data class ServerMetaResponse(
    val version: String = "",
    @SerialName("git_rev")
    val gitRev: String = "",
    @SerialName("server_time_ms")
    val serverTimeMs: Long = 0,
    val capabilities: List<String> = emptyList(),
    val branding: BrandingDto = BrandingDto(),
)

@Serializable
data class HealthResponse(
    val status: String = "",
    val version: String = "",
    @SerialName("git_rev")
    val gitRev: String = "",
    @SerialName("server_time_ms")
    val serverTimeMs: Long = 0,
    val capabilities: List<String> = emptyList(),
    @SerialName("instance_id")
    val instanceId: String? = null,
)

/** Standard error envelope: `{ "error": { "code", "message", "details"? } }`. */
@Serializable
data class ApiErrorEnvelope(
    val error: ApiErrorBody,
)

@Serializable
data class ApiErrorBody(
    val code: String = "internal",
    val message: String = "",
    val details: kotlinx.serialization.json.JsonElement? = null,
)

/** Put [key] → [value] into a query parameter map only when [value] is non-blank. */
internal fun MutableMap<String, String>.putIfNotBlank(key: String, value: String?) {
    value?.takeIf { it.isNotBlank() }?.let { put(key, it) }
}
