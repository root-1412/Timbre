package com.tafseel.app.core

import android.content.Context
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest

class ModelImportException(message: String) : IOException(message)

@Serializable
data class InstalledFile(
    val name: String,
    val path: String,
    val sha256: String,
)

@Serializable
data class InstalledModel(
    val id: String,
    val name: String,
    val version: String,
    val task: String,
    val engine: String,
    val files: List<InstalledFile>,
    @SerialName("installed_at_unix") val installedAtUnix: Long,
)

@Serializable
private data class InstalledIndex(
    @SerialName("schema_version") val schemaVersion: Int = 1,
    val models: List<InstalledModel> = emptyList(),
)

/**
 * Verifies a user-picked model file (or folder) and copies it into app-private
 * storage. The original download is never executed from its download folder.
 */
class ModelStore(private val context: Context) {
    private val root = File(context.filesDir, "Tafseel")
    private val modelsDir = File(root, "models")
    private val indexFile = File(root, "installed.json")
    private val json = Json {
        ignoreUnknownKeys = true
        prettyPrint = true
    }

    fun list(): List<InstalledModel> = readIndex().models

    fun remove(id: String) {
        val index = readIndex()
        if (index.models.none { it.id == id }) {
            throw ModelImportException("model `$id` is not installed")
        }
        writeIndex(index.copy(models = index.models.filterNot { it.id == id }))
        File(modelsDir, id).deleteRecursively()
    }

    fun import(uri: Uri, entry: ModelEntry): InstalledModel {
        val directory = File(modelsDir, entry.id)
        directory.mkdirs()
        try {
            return if (entry.files.size == 1) {
                importSingle(uri, entry, directory)
            } else {
                importTree(uri, entry, directory)
            }
        } catch (error: Exception) {
            directory.deleteRecursively()
            throw error
        }
    }

    private fun importSingle(uri: Uri, entry: ModelEntry, directory: File): InstalledModel {
        val expected = entry.files.firstOrNull()
            ?: throw ModelImportException("the catalog has no file for ${entry.name}")
        val actual = sha256(uri)
        if (!actual.equals(expected.sha256, ignoreCase = true)) {
            throw ModelImportException(
                "SHA-256 mismatch for ${expected.name}: expected ${expected.sha256}, got $actual",
            )
        }
        val target = File(directory, expected.name)
        copy(uri, target)
        return record(entry, listOf(InstalledFile(expected.name, target.absolutePath, actual)))
    }

    private fun importTree(uri: Uri, entry: ModelEntry, directory: File): InstalledModel {
        val tree = DocumentFile.fromTreeUri(context, uri)
            ?: throw ModelImportException("could not open the selected folder")
        val installed = mutableListOf<InstalledFile>()
        for (expected in entry.files) {
            val document = tree.findFile(expected.name)
                ?: throw ModelImportException("${expected.name} is missing from the selected folder")
            val actual = sha256(document.uri)
            if (!actual.equals(expected.sha256, ignoreCase = true)) {
                throw ModelImportException(
                    "SHA-256 mismatch for ${expected.name}: expected ${expected.sha256}, got $actual",
                )
            }
            val target = File(directory, expected.name)
            copy(document.uri, target)
            installed += InstalledFile(expected.name, target.absolutePath, actual)
        }
        return record(entry, installed)
    }

    private fun record(entry: ModelEntry, files: List<InstalledFile>): InstalledModel {
        val installed = InstalledModel(
            id = entry.id,
            name = entry.name,
            version = entry.version,
            task = entry.task,
            engine = entry.engine,
            files = files,
            installedAtUnix = System.currentTimeMillis() / 1000,
        )
        val index = readIndex()
        writeIndex(index.copy(models = index.models.filterNot { it.id == entry.id } + installed))
        return installed
    }

    private fun copy(uri: Uri, target: File) {
        target.parentFile?.mkdirs()
        val temporary = File(target.parentFile, ".${target.name}.tmp")
        context.contentResolver.openInputStream(uri)?.use { input ->
            FileOutputStream(temporary).use { output -> input.copyTo(output) }
        } ?: throw ModelImportException("could not read the selected file")
        if (!temporary.renameTo(target)) {
            temporary.copyTo(target, overwrite = true)
            temporary.delete()
        }
    }

    private fun sha256(uri: Uri): String {
        val input = context.contentResolver.openInputStream(uri)
            ?: throw ModelImportException("could not read the selected file")
        return input.use { sha256(it) }
    }

    private fun sha256(input: InputStream): String {
        val digest = MessageDigest.getInstance("SHA-256")
        val buffer = ByteArray(1024 * 1024)
        while (true) {
            val read = input.read(buffer)
            if (read <= 0) break
            digest.update(buffer, 0, read)
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }

    private fun readIndex(): InstalledIndex =
        if (!indexFile.exists()) {
            InstalledIndex()
        } else {
            json.decodeFromString<InstalledIndex>(indexFile.readText())
        }

    private fun writeIndex(index: InstalledIndex) {
        root.mkdirs()
        val temporary = File(root, ".installed.json.tmp")
        temporary.writeText(json.encodeToString(index))
        if (!temporary.renameTo(indexFile)) {
            temporary.copyTo(indexFile, overwrite = true)
            temporary.delete()
        }
    }
}
