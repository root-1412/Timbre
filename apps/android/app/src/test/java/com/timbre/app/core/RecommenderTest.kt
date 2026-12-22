package com.timbre.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RecommenderTest {
    private fun model(
        id: String,
        task: String = "clean-media",
        minRamMb: Long = 2048,
        recommendedRamMb: Long = 4096,
        minFreeDiskMb: Long = 500,
        platforms: List<String> = listOf("android-arm64"),
        cpuFeatures: List<String> = emptyList(),
        quality: Int = 3,
        speed: Int = 3,
        tags: List<String> = emptyList(),
    ) = ModelEntry(
        id = id,
        name = id,
        version = "1.0.0",
        task = task,
        engine = "onnx",
        downloadPage = "https://example.invalid/model",
        requirements = Requirements(
            platforms = platforms,
            minRamMb = minRamMb,
            recommendedRamMb = recommendedRamMb,
            minFreeDiskMb = minFreeDiskMb,
            cpuFeatures = cpuFeatures,
        ),
        quality = quality,
        speed = speed,
        tags = tags,
    )

    private fun hardware(
        totalRamMb: Long = 8192,
        availableRamMb: Long = 6000,
        freeDiskMb: Long = 50_000,
        neon: Boolean = true,
    ) = HardwareProfile(
        arch = "arm64",
        cpuBrand = "test cpu",
        physicalCores = 4,
        logicalCores = 8,
        totalRamMb = totalRamMb,
        availableRamMb = availableRamMb,
        freeDiskMb = freeDiskMb,
        isLowRamDevice = totalRamMb < 4096,
        neon = neon,
    )

    @Test
    fun recommendsBestScoringModelAndMarksFastest() {
        val catalog = ModelCatalog(
            models = listOf(
                model("balanced", quality = 4, speed = 3, tags = listOf("recommended")),
                model("fast", quality = 2, speed = 5),
            ),
        )

        val results = Recommender.forTask(catalog, hardware(), "clean-media")

        assertEquals("balanced", results.first().model.id)
        assertEquals(Verdict.Recommended, results.first().verdict)
        assertEquals(Verdict.Fastest, results.first { it.model.id == "fast" }.verdict)
    }

    @Test
    fun rejectsModelsThatNeedMoreRamThanTheDevice() {
        val catalog = ModelCatalog(
            models = listOf(model("large", minRamMb = 8192, recommendedRamMb = 8192)),
        )

        val result = Recommender.forTask(catalog, hardware(totalRamMb = 3072), "clean-media").single()

        assertEquals(Verdict.NotRecommended, result.verdict)
        assertFalse(result.usable)
        assertTrue(result.reasons.any { it.contains("RAM") })
    }

    @Test
    fun warnsWhenAvailableRamIsBelowRecommended() {
        val catalog = ModelCatalog(models = listOf(model("model", recommendedRamMb = 6000)))

        val result = Recommender.forTask(
            catalog,
            hardware(totalRamMb = 8192, availableRamMb = 1000),
            "clean-media",
        ).single()

        assertTrue(result.usable)
        assertTrue(result.warnings.any { it.contains("free") })
    }

    @Test
    fun warnsForMissingNeonAndUnknownCpuFeatures() {
        val catalog = ModelCatalog(
            models = listOf(model("model", cpuFeatures = listOf("neon", "made-up"))),
        )

        val result = Recommender.forTask(catalog, hardware(neon = false), "clean-media").single()

        assertTrue(result.warnings.any { it.contains("neon") })
        assertTrue(result.warnings.any { it.contains("made-up") })
    }

    @Test
    fun reportsUnverifiedX86CpuFeaturesWithoutClaimingTheyAreMissing() {
        val catalog = ModelCatalog(
            models = listOf(model("model", cpuFeatures = listOf("avx2"))),
        )

        val result = Recommender.forTask(catalog, hardware(), "clean-media").single()

        val warning = result.warnings.single { it.contains("avx2") }
        assertTrue(warning.contains("could not be verified"))
        assertFalse(warning.contains("lacks"))
    }

    @Test
    fun rejectsModelsForOtherPlatforms() {
        val catalog = ModelCatalog(
            models = listOf(model("windows-only", platforms = listOf("windows-x86_64"))),
        )

        val result = Recommender.forTask(catalog, hardware(), "clean-media").single()

        assertEquals(Verdict.NotRecommended, result.verdict)
        assertTrue(result.reasons.any { it.contains("android-arm64") })
    }
}
