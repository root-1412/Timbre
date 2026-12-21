package com.tafseel.app.core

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
    val freeDiskMb: Long,
    val isLowRamDevice: Boolean,
    val neon: Boolean,
) {
    val platformKey: String get() = "android-${normalizeArch(arch)}"
}

object HardwareProbe {
    fun detect(context: Context): HardwareProfile {
        val activityManager = context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val memory = ActivityManager.MemoryInfo().also { activityManager.getMemoryInfo(it) }
        val totalMb = memory.totalMem / (1024L * 1024L)
        val availableMb = memory.availMem / (1024L * 1024L)

        val stat = StatFs(context.filesDir.absolutePath)
        val freeDiskMb = stat.availableBlocksLong * stat.blockSizeLong / (1024L * 1024L)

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

private fun normalizeArch(arch: String): String = when (arch.lowercase()) {
    "arm64-v8a", "aarch64", "arm64" -> "arm64"
    "armeabi-v7a", "armv7", "arm" -> "arm"
    "x86_64", "x64", "amd64" -> "x86_64"
    "x86", "i686", "i386" -> "x86"
    else -> arch.lowercase()
}

fun formatMb(mb: Long): String =
    if (mb >= 1024) String.format("%.1f GB", mb / 1024.0) else "$mb MB"

fun modelSizeMb(model: ModelEntry): Long = model.totalSizeMb
