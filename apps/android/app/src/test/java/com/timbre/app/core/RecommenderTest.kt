package com.timbre.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RecommenderTest {
    private fun model(
        id: String,
        task: String = "clean-media",
        available: Boolean = true,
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
        available = available,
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
        os: String = "android",
        arch: String = "arm64",
        totalRamMb: Long = 8192,
        availableRamMb: Long = 6000,
        freeDiskMb: Long? = 50_000,
        neon: Boolean = true,
        avx2: Boolean = false,
        avx512f: Boolean = false,
        fma: Boolean = false,
    ) = HardwareProfile(
        os = os,
        arch = arch,
        cpuBrand = "test cpu",
        physicalCores = 4,
        logicalCores = 8,
        totalRamMb = totalRamMb,
        availableRamMb = availableRamMb,
        freeDiskMb = freeDiskMb,
        isLowRamDevice = totalRamMb < 4096,
        neon = neon,
        avx2 = avx2,
        avx512f = avx512f,
        fma = fma,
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
    fun warnsForMissingCpuFeatures() {
        val catalog = ModelCatalog(
            models = listOf(model("model", cpuFeatures = listOf("neon", "avx2"))),
        )

        val result = Recommender.forTask(catalog, hardware(neon = false, avx2 = false), "clean-media").single()

        assertTrue(result.warnings.contains("CPU lacks neon; inference will be slower"))
        assertTrue(result.warnings.contains("CPU lacks avx2; inference will be slower"))
    }

    @Test
    fun doesNotWarnWhenRequiredCpuFeatureIsSupported() {
        val catalog = ModelCatalog(
            models = listOf(model("model", cpuFeatures = listOf("avx2", "fma"))),
        )

        val result = Recommender.forTask(
            catalog,
            hardware(os = "Linux", arch = "AMD64", avx2 = true, fma = true),
            "clean-media",
        ).single()

        assertFalse(result.warnings.any { it.contains("CPU lacks") })
    }

    @Test
    fun rejectsModelsForOtherPlatformsWithSupportedList() {
        val catalog = ModelCatalog(
            models = listOf(model("windows-only", platforms = listOf("windows-x86_64", "Linux-AMD64"))),
        )

        val result = Recommender.forTask(catalog, hardware(), "clean-media").single()

        assertEquals(Verdict.NotRecommended, result.verdict)
        assertEquals(
            listOf("not available for android-arm64 (supported: windows-x86_64, linux-x86_64)"),
            result.reasons,
        )
    }

    @Test
    fun matchesPlatformAliasesAndAny() {
        val catalog = ModelCatalog(
            models = listOf(
                model("any-platform", platforms = listOf("any")),
                model("linux-only", platforms = listOf("Linux-AMD64")),
            ),
        )

        val results = Recommender.forTask(
            catalog,
            hardware(os = "Linux", arch = "x86_64"),
            "clean-media",
        )

        assertEquals(listOf("any-platform", "linux-only"), results.map { it.model.id })
        assertTrue(results.all { it.usable })
    }

    @Test
    fun skipsDiskFloorWhenFreeDiskIsUnknown() {
        val catalog = ModelCatalog(
            models = listOf(model("model", minFreeDiskMb = 10_000)),
        )

        val result = Recommender.forTask(catalog, hardware(freeDiskMb = null), "clean-media").single()

        assertTrue(result.usable)
        assertEquals(emptyList<String>(), result.warnings)
    }

    @Test
    fun excludesUnavailableModelsAndNonActionableTasks() {
        val catalog = ModelCatalog(
            models = listOf(
                model("available", available = true),
                model("planned", available = false),
                model("denoise", task = "denoise", available = true),
            ),
        )

        val clean = Recommender.evaluate(catalog, hardware(), "clean-media")
        assertEquals(listOf("available"), clean.map { it.model.id })
        assertEquals(emptyList<Recommendation>(), Recommender.evaluate(catalog, hardware(), "denoise"))
        assertEquals(
            listOf("clean-media"),
            Recommender.all(catalog, hardware()).map { it.first },
        )
    }
}
