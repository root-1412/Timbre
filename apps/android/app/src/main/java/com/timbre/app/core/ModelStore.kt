package com.timbre.app.core

import android.content.Context
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File
import java.io.IOException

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

internal class ModelIndexFile(private val root: File) {
    private val indexFile = File(root, "installed.json")
    private val json = Json {
        ignoreUnknownKeys = true
        prettyPrint = true
    }

    fun list(): List<InstalledModel> = read().models

    fun contains(id: String): Boolean = list().any { it.id == id }

    fun upsert(model: InstalledModel) {
        val index = read()
        write(index.copy(models = index.models.filterNot { it.id == model.id } + model))
    }

    fun remove(id: String) {
        val index = read()
        write(index.copy(models = index.models.filterNot { it.id == id }))
    }

    private fun read(): InstalledIndex =
        if (!indexFile.exists()) {
            InstalledIndex()
        } else {
            json.decodeFromString<InstalledIndex>(indexFile.readText())
        }

    private fun write(index: InstalledIndex) {
        root.mkdirs()
        val temporary = File(root, ".installed.json.tmp")
        temporary.writeText(json.encodeToString(index))
        if (!temporary.renameTo(indexFile)) {
            temporary.copyTo(indexFile, overwrite = true)
            temporary.delete()
        }
    }
}

/**
 * Verifies a user-picked model file (or folder) and copies it into app-private
 * storage. The original download is never executed from its download folder.
 */
class ModelStore(private val context: Context) {
    private val root = File(context.filesDir, "Timbre")
    private val modelsDir = File(root, "models")
    private val index = ModelIndexFile(root)

    fun list(): List<InstalledModel> = index.list()

    fun remove(id: String) {
        if (!isSafeModelComponent(id)) {
            throw ModelImportException("invalid model id `$id`")
        }
        if (!index.contains(id)) {
            throw ModelImportException("model `$id` is not installed")
        }
        index.remove(id)
        File(modelsDir, id).deleteRecursively()
    }

    fun import(uri: Uri, entry: ModelEntry): InstalledModel {
        validateEntry(entry)
        if (!modelsDir.exists() && !modelsDir.mkdirs()) {
            throw ModelImportException("could not create models directory")
        }
        val staging = File(modelsDir, "stage-${entry.id}-${System.nanoTime()}")
        if (!staging.mkdirs()) {
            throw ModelImportException("could not create staging directory for ${entry.name}")
        }
        try {
            return if (entry.files.size == 1) {
                importSingle(uri, entry, staging)
            } else {
                importTree(uri, entry, staging)
            }
        } catch (error: Exception) {
            staging.deleteRecursively()
            throw error
        }
    }

    private fun validateEntry(entry: ModelEntry) {
        if (!isSafeModelComponent(entry.id)) {
            throw ModelImportException("invalid model id `${entry.id}`")
        }
        for (file in entry.files) {
            if (!isSafeModelComponent(file.name)) {
                throw ModelImportException("invalid file name `${file.name}` for ${entry.name}")
            }
        }
    }

    private fun importSingle(uri: Uri, entry: ModelEntry, staging: File): InstalledModel {
        val expected = entry.files.firstOrNull()
            ?: throw ModelImportException("the catalog has no file for ${entry.name}")
        val staged = File(staging, expected.name)
        val actual = context.contentResolver.openInputStream(uri)?.use { input ->
            copyAndVerify(input, staged, expected.sha256)
        } ?: throw ModelImportException("could not read the selected file")
        val files = listOf(installedFile(entry, expected.name, actual))
        return commit(entry, staging, files)
    }

    private fun importTree(uri: Uri, entry: ModelEntry, staging: File): InstalledModel {
        val tree = DocumentFile.fromTreeUri(context, uri)
            ?: throw ModelImportException("could not open the selected folder")
        val installed = mutableListOf<InstalledFile>()
        for (expected in entry.files) {
            val document = tree.findFile(expected.name)
                ?: throw ModelImportException("${expected.name} is missing from the selected folder")
            val staged = File(staging, expected.name)
            val actual = context.contentResolver.openInputStream(document.uri)?.use { input ->
                copyAndVerify(input, staged, expected.sha256)
            } ?: throw ModelImportException("could not read ${expected.name}")
            installed += installedFile(entry, expected.name, actual)
        }
        return commit(entry, staging, installed)
    }

    private fun installedFile(entry: ModelEntry, name: String, sha256: String): InstalledFile {
        val target = File(File(modelsDir, entry.id), name)
        return InstalledFile(name, target.absolutePath, sha256)
    }

    private fun commit(
        entry: ModelEntry,
        staging: File,
        files: List<InstalledFile>,
    ): InstalledModel {
        var recorded: InstalledModel? = null
        swapModelDirectory(modelsDir, entry.id, staging) {
            recorded = record(entry, files)
        }
        return recorded ?: throw ModelImportException("model `${entry.id}` was not recorded")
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
        index.upsert(installed)
        return installed
    }
}
