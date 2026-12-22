package com.timbre.app.core

enum class Verdict(val label: String) {
    Recommended("Recommended"),
    Fastest("Fastest"),
    BestQuality("Best quality"),
    Compatible("Compatible"),
    NotRecommended("Not recommended"),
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
    ): List<Pair<String, List<Recommendation>>> {
        val tasks = catalog.models.map { it.task }.distinct()
            .sortedBy { Tasks.order.indexOf(it).let { index -> if (index < 0) 99 else index } }
        return tasks.map { task -> task to forTask(catalog, hardware, task) }
    }

    fun forTask(
        catalog: ModelCatalog,
        hardware: HardwareProfile,
        task: String,
    ): List<Recommendation> {
        val results = catalog.models
            .filter { it.task == task }
            .map { evaluate(it, hardware) }
            .sortedWith(compareByDescending<Recommendation> { it.usable }.thenByDescending { it.score })
            .toMutableList()

        val usableIndices = results.indices.filter { results[it].usable }
        if (usableIndices.isEmpty()) return results

        val bestIndex = usableIndices.maxByOrNull { results[it].score }!!
        val fastestIndex = usableIndices.maxByOrNull { results[it].model.speed }!!
        val bestQualityIndex = usableIndices.maxByOrNull { results[it].model.quality }!!

        results[bestIndex] = results[bestIndex].copy(verdict = Verdict.Recommended)
        if (fastestIndex != bestIndex) {
            results[fastestIndex] = results[fastestIndex].copy(verdict = Verdict.Fastest)
        }
        if (bestQualityIndex != bestIndex && bestQualityIndex != fastestIndex) {
            results[bestQualityIndex] = results[bestQualityIndex].copy(verdict = Verdict.BestQuality)
        }
        return results
    }

    private fun evaluate(model: ModelEntry, hardware: HardwareProfile): Recommendation {
        val requirements = model.requirements
        val reasons = mutableListOf<String>()
        val warnings = mutableListOf<String>()

        val platformOk = requirements.platforms.isEmpty() ||
            requirements.platforms.any { it == "any" || it == hardware.platformKey }
        if (!platformOk) {
            reasons += "not available for ${hardware.platformKey}"
        }
        if (hardware.totalRamMb < requirements.minRamMb) {
            reasons += "needs at least ${formatMb(requirements.minRamMb)} RAM (this device has ${formatMb(hardware.totalRamMb)})"
        }
        if (hardware.freeDiskMb < requirements.minFreeDiskMb) {
            reasons += "needs at least ${formatMb(requirements.minFreeDiskMb)} free disk"
        }
        if (reasons.isNotEmpty()) {
            return Recommendation(model, Verdict.NotRecommended, 0f, reasons, warnings)
        }

        if (requirements.recommendedRamMb > hardware.availableRamMb) {
            warnings += "close other apps: ${formatMb(hardware.availableRamMb)} free, ${formatMb(requirements.recommendedRamMb)} recommended"
        }
        requirements.cpuFeatures.forEach { feature ->
            when (feature) {
                // HardwareProbe only records ARM NEON support; do not claim x86
                // features are absent when the device capability was not probed.
                "avx2", "avx512f", "fma" ->
                    warnings += "CPU feature `$feature` could not be verified on this device"
                "neon" -> if (!hardware.neon) warnings += "CPU lacks $feature; inference will be slower"
                else -> warnings += "unknown CPU requirement `$feature` was not checked"
            }
        }
        if (requirements.estimatedRtf >= 4f) {
            warnings += "slow on this device (about ${"%.1f".format(requirements.estimatedRtf)}x real time)"
        }

        val ramFit = when {
            hardware.totalRamMb >= requirements.recommendedRamMb -> 2f
            hardware.totalRamMb >= requirements.minRamMb -> 1f
            else -> 0f
        }
        val score = model.quality * 2f + model.speed + ramFit +
            (if (model.tags.contains("recommended")) 0.5f else 0f) -
            warnings.size * 0.75f

        reasons += "fits: ${model.totalSizeMb} MB download, from ${formatMb(requirements.minRamMb)} RAM"
        if (requirements.estimatedRtf > 0f) {
            reasons += "about ${formatMinutes(requirements.estimatedRtf)} per 4-minute file"
        }
        if (requirements.stems.isNotEmpty()) {
            reasons += "stems: ${requirements.stems.joinToString(", ")}"
        }

        return Recommendation(model, Verdict.Compatible, score, reasons, warnings)
    }
}

fun formatMinutes(rtf: Float): String =
    if (rtf <= 0f) "" else "%.1f min".format((240f * rtf) / 60f)
