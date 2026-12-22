package com.timbre.app.core

import java.util.Locale

enum class Verdict(val label: String, val serializedLabel: String) {
    Recommended("Recommended", "recommended"),
    Fastest("Fastest", "fastest"),
    BestQuality("Best quality", "best-quality"),
    Compatible("Compatible", "compatible"),
    NotRecommended("Not recommended", "not-recommended"),
}

data class Recommendation(
    val model: ModelEntry,
    val verdict: Verdict,
    val score: Float,
    val reasons: List<String>,
    val warnings: List<String>,
) {
    val usable: Boolean get() = verdict != Verdict.NotRecommended
}

object Recommender {
    fun all(
        catalog: ModelCatalog,
        hardware: HardwareProfile,
    ): List<Pair<String, List<Recommendation>>> =
        catalog.tasks().map { task -> task to evaluate(catalog, hardware, task) }

    fun forTask(
        catalog: ModelCatalog,
        hardware: HardwareProfile,
        task: String,
    ): List<Recommendation> = evaluate(catalog, hardware, task)

    fun evaluate(
        catalog: ModelCatalog,
        hardware: HardwareProfile,
        task: String,
    ): List<Recommendation> {
        if (!Tasks.isActionable(task)) return emptyList()
        val results = catalog.actionableForTask(task)
            .map { evaluateModel(it, hardware) }
            .sortedWith(compareByDescending<Recommendation> { it.usable }.thenByDescending { it.score })
            .toMutableList()

        assignVerdicts(results)
        return results
    }

    private fun assignVerdicts(results: MutableList<Recommendation>) {
        val usableIndices = results.indices.filter { results[it].usable }
        if (usableIndices.isEmpty()) return

        val bestScoreIndex = lastMaxBy(usableIndices) { results[it].score }
        val fastestIndex = lastMaxBy(usableIndices) { results[it].model.speed }
        val bestQualityIndex = lastMaxBy(usableIndices) { results[it].model.quality }

        results[bestScoreIndex] = results[bestScoreIndex].copy(verdict = Verdict.Recommended)
        if (fastestIndex != bestScoreIndex) {
            results[fastestIndex] = results[fastestIndex].copy(verdict = Verdict.Fastest)
        }
        if (bestQualityIndex != bestScoreIndex && bestQualityIndex != fastestIndex) {
            results[bestQualityIndex] = results[bestQualityIndex].copy(verdict = Verdict.BestQuality)
        }
    }

    private fun <T : Comparable<T>> lastMaxBy(indices: List<Int>, selector: (Int) -> T): Int {
        var bestIndex = indices.first()
        var bestValue = selector(bestIndex)
        for (index in indices.drop(1)) {
            val value = selector(index)
            if (value >= bestValue) {
                bestIndex = index
                bestValue = value
            }
        }
        return bestIndex
    }

    private fun evaluateModel(model: ModelEntry, hardware: HardwareProfile): Recommendation {
        val requirements = model.requirements
        val reasons = mutableListOf<String>()
        val warnings = mutableListOf<String>()

        val platformKey = hardware.platformKey
        val platforms = requirements.platforms
        val platformOk = platforms.isEmpty() || platforms.any { platform ->
            val normalized = normalizePlatformKey(platform) ?: platform
            normalized == "any" || normalized == platformKey
        }
        if (!platformOk) {
            val supported = if (platforms.isEmpty()) {
                ""
            } else {
                " (supported: ${platforms.joinToString(", ") { normalizePlatformKey(it) ?: it }})"
            }
            reasons += "not available for $platformKey$supported"
            return Recommendation(model, Verdict.NotRecommended, 0f, reasons, warnings)
        }
        if (hardware.totalRamMb < requirements.minRamMb) {
            reasons += "needs at least ${requirements.minRamMb} MB RAM (this device has ${hardware.totalRamMb})"
        }
        hardware.freeDiskMb?.let { freeDiskMb ->
            if (freeDiskMb < requirements.minFreeDiskMb) {
                reasons += "needs at least ${requirements.minFreeDiskMb} MB free disk (this device has $freeDiskMb)"
            }
        }
        if (reasons.isNotEmpty()) {
            return Recommendation(model, Verdict.NotRecommended, 0f, reasons, warnings)
        }

        if (requirements.recommendedRamMb > hardware.availableRamMb) {
            warnings += "close other apps first: ${hardware.availableRamMb} MB free, ${requirements.recommendedRamMb} MB recommended"
        }
        requirements.cpuFeatures.forEach { feature ->
            if (!hardware.supports(feature)) {
                warnings += "CPU lacks $feature; inference will be slower"
            }
        }
        if (requirements.estimatedRtf >= 4f) {
            warnings += "slow on this class of CPU (about ${formatOneDecimal(requirements.estimatedRtf)}x real time)"
        }

        val ramFit = when {
            hardware.totalRamMb >= requirements.recommendedRamMb -> 2f
            hardware.totalRamMb >= requirements.minRamMb -> 1f
            else -> 0f
        }
        val score = model.quality * 2f + model.speed + ramFit +
            (if (model.tags.contains("recommended")) 0.5f else 0f) -
            warnings.size * 0.75f

        reasons += "fits: ${model.totalSizeMb} MB download, from ${requirements.minRamMb} MB RAM"
        if (requirements.estimatedRtf > 0f) {
            reasons += "about ${formatOneDecimal((240f * requirements.estimatedRtf) / 60f)} min for a 4-minute file"
        }
        if (requirements.stems.isNotEmpty()) {
            reasons += "stems: ${requirements.stems.joinToString(", ")}"
        }

        return Recommendation(model, Verdict.Compatible, score, reasons, warnings)
    }
}

fun formatOneDecimal(value: Float): String =
    String.format(Locale.ROOT, "%.1f", value)

fun formatMinutes(rtf: Float): String =
    if (rtf <= 0f) "" else "${formatOneDecimal((240f * rtf) / 60f)} min"
