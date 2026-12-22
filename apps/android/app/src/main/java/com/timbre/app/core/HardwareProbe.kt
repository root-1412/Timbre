package com.timbre.app.core

import android.app.ActivityManager
import android.content.Context
import android.os.Build
import android.os.StatFs
import java.io.File

data class HardwareProfile(
    val os: String = "android",
    val arch: String,
    val cpuBrand: String,
    val physicalCores: Int,
    val logicalCores: Int,
    val totalRamMb: Long,
    val availableRamMb: Long,
    val freeDiskMb: Long?,
    val isLowRamDevice: Boolean,
    val neon: Boolean,
    val avx2: Boolean = false,
    val avx512f: Boolean = false,
    val fma: Boolean = false,
) {
    val platformKey: String get() = "${normalizeOs(os)}-${normalizeArch(arch)}"

    fun supports(feature: String): Boolean = when (feature) {
        "avx2" -> avx2
        "avx512f" -> avx512f
        "fma" -> fma
        "neon" -> neon
        else -> false
    }
}

object HardwareProbe {
    fun detect(context: Context): HardwareProfile {
        val activityManager = context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val memory = ActivityManager.MemoryInfo().also { activityManager.getMemoryInfo(it) }
        val totalMb = memory.totalMem / (1024L * 1024L)
        val availableMb = memory.availMem / (1024L * 1024L)

        val freeDiskMb = runCatching {
            val stat = StatFs(context.filesDir.absolutePath)
            stat.availableBlocksLong * stat.blockSizeLong / (1024L * 1024L)
        }.getOrNull()

        val arch = Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown"
        val soc = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            listOfNotNull(Build.SOC_MANUFACTURER, Build.SOC_MODEL)
                .filter { it.isNotBlank() }
                .joinToString(" ")
                .ifBlank { Build.HARDWARE ?: "unknown" }
        } else {
            listOfNotNull(Build.MANUFACTURER, Build.HARDWARE)
                .filter { it.isNotBlank() }
                .joinToString(" ")
                .ifBlank { "unknown" }
        }

        val cores = Runtime.getRuntime().availableProcessors().coerceAtLeast(1)
        return HardwareProfile(
            arch = arch,
            cpuBrand = soc,
            physicalCores = cores,
            logicalCores = cores,
            totalRamMb = totalMb,
            availableRamMb = availableMb,
            freeDiskMb = freeDiskMb,
            isLowRamDevice = activityManager.isLowRamDevice || totalMb < 4096,
            neon = arch.startsWith("arm") || arch.startsWith("aarch"),
        )
    }
}

fun normalizeOs(os: String): String = when (os.lowercase()) {
    "win", "win32", "windows" -> "windows"
    "darwin", "mac", "macos" -> "macos"
    "android" -> "android"
    else -> os.lowercase()
}

fun normalizeArch(arch: String): String = when (arch.lowercase()) {
    "arm64-v8a", "aarch64", "arm64" -> "arm64"
    "armeabi-v7a", "armv7", "armv7l", "arm" -> "arm"
    "x86_64", "x64", "amd64" -> "x86_64"
    "x86", "i686", "i386" -> "x86"
    else -> arch.lowercase()
}

/** Parse and normalize a catalog platform key the same way as Rust's `PlatformKey`. */
fun normalizePlatformKey(value: String): String? {
    val trimmed = value.trim()
    if (trimmed.isEmpty()) return null
    if (trimmed.equals("any", ignoreCase = true)) return "any"
    val valid = trimmed.all { character ->
        character in 'a'..'z' ||
            character in 'A'..'Z' ||
            character in '0'..'9' ||
            character == '-' ||
            character == '_' ||
            character == '.'
    }
    if (!valid) return null
    val separator = trimmed.indexOf('-')
    if (separator < 0) return null
    val os = trimmed.substring(0, separator)
    val arch = trimmed.substring(separator + 1)
    return "${normalizeOs(os)}-${normalizeArch(arch)}"
}

fun formatMb(mb: Long): String =
    if (mb >= 1024) String.format("%.1f GB", mb / 1024.0) else "$mb MB"

fun modelSizeMb(model: ModelEntry): Long = model.totalSizeMb
