package com.tafseel.app.core

import android.content.Context
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

@Serializable
data class ModelCatalog(
    @SerialName("schema_version") val schemaVersion: Int = 1,
    @SerialName("updated_at") val updatedAt: String = "",
    val models: List<ModelEntry> = emptyList(),
)

@Serializable
data class ModelEntry(
    val id: String,
    val name: String,
    val version: String = "",
    val task: String,
    val engine: String,
    val description: String = "",
    val homepage: String = "",
    @SerialName("download_page") val downloadPage: String,
    val license: String = "",
    val files: List<ModelFile> = emptyList(),
    val requirements: Requirements = Requirements(),
    val quality: Int = 3,
    val speed: Int = 3,
    val tags: List<String> = emptyList(),
) {
    val totalSizeBytes: Long get() = files.sumOf { it.sizeBytes }
    val totalSizeMb: Long get() = totalSizeBytes / (1024 * 1024)
}

@Serializable
data class ModelFile(
    val name: String,
    val url: String = "",
    val sha256: String,
    @SerialName("size_bytes") val sizeBytes: Long = 0,
)

@Serializable
data class Requirements(
    val platforms: List<String> = emptyList(),
    @SerialName("min_ram_mb") val minRamMb: Long = 0,
    @SerialName("recommended_ram_mb") val recommendedRamMb: Long = 0,
    @SerialName("min_free_disk_mb") val minFreeDiskMb: Long = 0,
    @SerialName("cpu_features") val cpuFeatures: List<String> = emptyList(),
    @SerialName("estimated_rtf") val estimatedRtf: Float = 0f,
    val stems: List<String> = emptyList(),
)

object Tasks {
    val order = listOf(
        "clean-media",
        "music-4stem",
        "denoise",
        "transcription",
        "text-prompt-separation",
    )

    fun title(task: String): String = when (task) {
        "clean-media" -> "Clean Media"
        "music-4stem" -> "Music Stems"
        "denoise" -> "Denoise"
        "transcription" -> "Transcribe"
        "text-prompt-separation" -> "Prompt Isolation"
        else -> task
    }

    fun subtitle(task: String): String = when (task) {
        "clean-media" -> "Dialogue · Music · Sound effects"
        "music-4stem" -> "Vocals · Drums · Bass · Other"
        "denoise" -> "Speech and voice memos"
        "transcription" -> "Speech to text"
        "text-prompt-separation" -> "Isolate any sound by description"
        else -> ""
    }
}

object CatalogLoader {
    private val json = Json { ignoreUnknownKeys = true }

    fun decode(text: String): ModelCatalog {
        val catalog = json.decodeFromString<ModelCatalog>(text)
        require(catalog.schemaVersion == 1) {
            "unsupported catalog schema_version ${catalog.schemaVersion}"
        }
        require(catalog.models.isNotEmpty()) { "model catalog is empty" }
        return catalog
    }

    fun load(context: Context): ModelCatalog =
        context.assets.open("catalog/models.json").bufferedReader().use { reader ->
            decode(reader.readText())
        }
}
