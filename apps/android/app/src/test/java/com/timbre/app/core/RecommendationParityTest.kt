package com.timbre.app.core

import java.io.File
import kotlin.math.abs
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

@Serializable
private data class ParityFixture(val cases: List<ParityCase>)

@Serializable
private data class ParityCase(
    val name: String = "",
    val task: String,
    val hardware: ParityHardware,
    val expected: List<ParityExpectedRecommendation>,
)

@Serializable
private data class ParityHardware(
    val os: String = "android",
    val arch: String,
    @SerialName("cpu_brand") val cpuBrand: String = "",
    @SerialName("physical_cores") val physicalCores: Int,
    @SerialName("logical_cores") val logicalCores: Int,
    @SerialName("total_ram_mb") val totalRamMb: Long,
    @SerialName("available_ram_mb") val availableRamMb: Long,
    @SerialName("free_disk_mb") val freeDiskMb: Long? = null,
    @SerialName("is_low_ram_device") val isLowRamDevice: Boolean = false,
    @SerialName("cpu_features") val cpuFeatures: ParityCpuFeatures = ParityCpuFeatures(),
) {
    fun toProfile() = HardwareProfile(
        os = os,
        arch = arch,
        cpuBrand = cpuBrand,
        physicalCores = physicalCores,
        logicalCores = logicalCores,
        totalRamMb = totalRamMb,
        availableRamMb = availableRamMb,
        freeDiskMb = freeDiskMb,
        isLowRamDevice = isLowRamDevice,
        neon = cpuFeatures.neon,
        avx2 = cpuFeatures.avx2,
        avx512f = cpuFeatures.avx512f,
        fma = cpuFeatures.fma,
    )
}

@Serializable
private data class ParityCpuFeatures(
    val avx2: Boolean = false,
    val avx512f: Boolean = false,
    val fma: Boolean = false,
    val neon: Boolean = false,
)

@Serializable
private data class ParityExpectedRecommendation(
    @SerialName("model_id") val modelId: String,
    val verdict: String,
    val score: Float,
    val reasons: List<String>,
    val warnings: List<String>,
)

class RecommendationParityTest {
    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun kotlinRecommendationsMatchSharedRustFixture() {
        val fixtureFile = findFixture()
        val fixture = json.decodeFromString<ParityFixture>(fixtureFile.readText())
        val catalogFile = File(fixtureFile.parentFile, "models.json")
        assertTrue("shared catalog not found at ${catalogFile.absolutePath}", catalogFile.isFile)
        val catalog = CatalogLoader.decode(catalogFile.readText())

        assertTrue("fixture should contain cases", fixture.cases.isNotEmpty())

        for (case in fixture.cases) {
            val actual = Recommender.evaluate(catalog, case.hardware.toProfile(), case.task)
            assertEquals(
                "${case.name}: recommendation count",
                case.expected.size,
                actual.size,
            )
            for ((index, pair) in actual.zip(case.expected).withIndex()) {
                val (recommendation, expected) = pair
                val context = "${case.name} index $index"
                assertEquals("$context: model id", expected.modelId, recommendation.model.id)
                assertEquals(
                    "$context: verdict",
                    expected.verdict,
                    recommendation.verdict.serializedLabel,
                )
                assertTrue(
                    "$context: score ${recommendation.score} != ${expected.score}",
                    abs(recommendation.score - expected.score) < 0.0001f,
                )
                assertEquals("$context: reasons", expected.reasons, recommendation.reasons)
                assertEquals("$context: warnings", expected.warnings, recommendation.warnings)
            }
        }
    }

    private fun findFixture(): File {
        var directory: File? = File(System.getProperty("user.dir") ?: ".").absoluteFile
        while (directory != null) {
            val candidate = File(directory, "assets/catalog/recommendation_parity.json")
            if (candidate.isFile) return candidate
            directory = directory.parentFile
        }
        error("assets/catalog/recommendation_parity.json not found from ${System.getProperty("user.dir")}")
    }
}
