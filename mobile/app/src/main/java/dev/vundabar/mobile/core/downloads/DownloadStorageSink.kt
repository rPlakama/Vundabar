package dev.vundabar.mobile.core.downloads

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.OutputStream

/** Destination sink abstracting POSIX files and SAF `content://` document trees. */
interface DownloadStorageSink {
    val storageKind: DownloadStorageKind
    val destinationUri: String
    val supportsAppendResume: Boolean

    fun existingPartialBytes(): Long
    fun openOutput(append: Boolean): OutputStream
    fun finalizeTransfer(): String
    fun delete()
}

/** Atomic POSIX sink writing into `<target>.part` and renaming on completion. */
class PosixFileSink(private val targetFile: File) : DownloadStorageSink {
    private val partFile = File(targetFile.parentFile, "${targetFile.name}.part")

    override val storageKind: DownloadStorageKind = DownloadStorageKind.InternalApp
    override val destinationUri: String get() = targetFile.absolutePath
    override val supportsAppendResume: Boolean = true

    override fun existingPartialBytes(): Long = if (partFile.isFile) partFile.length() else 0L

    override fun openOutput(append: Boolean): OutputStream {
        targetFile.parentFile?.mkdirs()
        return FileOutputStream(partFile, append)
    }

    override fun finalizeTransfer(): String {
        if (!partFile.exists()) {
            if (targetFile.isFile) return targetFile.absolutePath
            throw IOException("Partial download file missing: ${partFile.name}")
        }
        if (targetFile.exists()) targetFile.delete()
        if (!partFile.renameTo(targetFile)) {
            partFile.copyTo(targetFile, overwrite = true)
            partFile.delete()
        }
        return targetFile.absolutePath
    }

    override fun delete() {
        partFile.delete()
        targetFile.delete()
    }
}

/**
 * Platform `DocumentsContract` sink for user-selected SAF folders (no extra
 * `androidx.documentfile` dependency). Creates `<scopeSubdir>/<fileName>`.
 */
class SafTreeSink(
    private val context: Context,
    private val treeUri: Uri,
    private val scopeSubdir: String,
    private val fileName: String,
    private val mimeType: String,
    existingDocumentUri: Uri? = null,
) : DownloadStorageSink {
    private var docUri: Uri? = existingDocumentUri

    override val storageKind: DownloadStorageKind = DownloadStorageKind.SafTree
    override val destinationUri: String get() = docUri?.toString() ?: treeUri.toString()
    override val supportsAppendResume: Boolean = false

    override fun existingPartialBytes(): Long = 0L

    override fun openOutput(append: Boolean): OutputStream {
        val resolver = context.contentResolver
        docUri?.let { runCatching { DocumentsContract.deleteDocument(resolver, it) } }
        val parentDoc = ensureChildDirectory(treeUri, scopeSubdir)
            ?: throw IOException("Could not open selected folder for $scopeSubdir")
        val created = DocumentsContract.createDocument(resolver, parentDoc, mimeType, fileName)
            ?: throw IOException("Could not create document $fileName in selected folder")
        docUri = created
        return resolver.openOutputStream(created, "w")
            ?: throw IOException("Could not open output stream for $fileName")
    }

    override fun finalizeTransfer(): String = docUri?.toString()
        ?: throw IOException("SAF document was not created")

    override fun delete() {
        val uri = docUri ?: return
        runCatching { DocumentsContract.deleteDocument(context.contentResolver, uri) }
        docUri = null
    }

    private fun ensureChildDirectory(rootTreeUri: Uri, name: String): Uri? {
        val resolver = context.contentResolver
        val rootDocId = runCatching { DocumentsContract.getTreeDocumentId(rootTreeUri) }.getOrNull()
            ?: return null
        val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(rootTreeUri, rootDocId)
        val projection = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
        )
        runCatching {
            resolver.query(childrenUri, projection, null, null, null)?.use { cursor ->
                while (cursor.moveToNext()) {
                    val docId = cursor.getString(0)
                    val displayName = cursor.getString(1)
                    val mime = cursor.getString(2)
                    if (displayName == name && mime == DocumentsContract.Document.MIME_TYPE_DIR) {
                        return DocumentsContract.buildDocumentUriUsingTree(rootTreeUri, docId)
                    }
                }
            }
        }
        val parentDocUri = DocumentsContract.buildDocumentUriUsingTree(rootTreeUri, rootDocId)
        return runCatching {
            DocumentsContract.createDocument(
                resolver,
                parentDocUri,
                DocumentsContract.Document.MIME_TYPE_DIR,
                name,
            )
        }.getOrNull()
    }

    companion object {
        /** Best-effort readable name for a SAF tree URI. */
        fun displayNameForTree(treeUri: Uri): String {
            val docId = runCatching { DocumentsContract.getTreeDocumentId(treeUri) }.getOrNull()
            if (!docId.isNullOrBlank()) {
                val tail = docId.substringAfterLast(':').substringAfterLast('/').trim()
                if (tail.isNotEmpty()) return tail
            }
            return treeUri.lastPathSegment?.substringAfterLast(':')?.ifBlank { "Custom folder" }
                ?: "Custom folder"
        }
    }
}
