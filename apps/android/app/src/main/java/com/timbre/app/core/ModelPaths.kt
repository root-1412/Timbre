package com.timbre.app.core

import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest

internal fun isSafeModelComponent(value: String): Boolean {
    if (value.isEmpty() || value == "." || value == "..") return false
    return value.none { it == '/' || it == '\\' || it == '\u0000' }
}

internal fun copyAndVerify(input: InputStream, target: File, expectedSha256: String): String {
    val parent = target.parentFile
        ?: throw IOException("model target has no parent directory: $target")
    if (!parent.exists() && !parent.mkdirs()) {
        throw IOException("could not create directory $parent")
    }
    val temporary = File(parent, ".${target.name}.tmp")
    val digest = MessageDigest.getInstance("SHA-256")
    try {
        FileOutputStream(temporary).use { output ->
            val buffer = ByteArray(1024 * 1024)
            while (true) {
                val read = input.read(buffer)
                if (read <= 0) break
                digest.update(buffer, 0, read)
                output.write(buffer, 0, read)
            }
        }
        val actual = digest.digest().joinToString("") { "%02x".format(it) }
        if (!actual.equals(expectedSha256, ignoreCase = true)) {
            temporary.delete()
            throw ModelImportException(
                "SHA-256 mismatch for ${target.name}: expected $expectedSha256, got $actual",
            )
        }
        moveFile(temporary, target)
        return actual
    } catch (error: Exception) {
        temporary.delete()
        throw error
    }
}

internal fun swapModelDirectory(
    modelsDir: File,
    id: String,
    staging: File,
    record: () -> Unit,
) {
    if (!modelsDir.exists() && !modelsDir.mkdirs()) {
        throw IOException("could not create models directory $modelsDir")
    }
    val target = File(modelsDir, id)
    val backup = File(modelsDir, ".backup-$id-${System.nanoTime()}")
    val hadExisting = target.exists()
    var backedUp = false
    try {
        if (hadExisting) {
            moveDirectory(target, backup)
            backedUp = true
        }
        moveDirectory(staging, target)
        record()
        if (hadExisting) backup.deleteRecursively()
    } catch (error: Throwable) {
        val rollbackFailures = mutableListOf<Throwable>()
        fun deleteTargetForRollback() {
            if (target.exists() && !target.deleteRecursively()) {
                rollbackFailures += IOException("could not remove directory $target during rollback")
            }
        }
        if (backedUp) {
            deleteTargetForRollback()
            if (backup.exists()) {
                try {
                    moveDirectory(backup, target)
                } catch (rollbackError: Throwable) {
                    rollbackFailures += rollbackError
                }
            }
        } else if (!hadExisting) {
            deleteTargetForRollback()
        }
        rollbackFailures.forEach { error.addSuppressed(it) }
        throw error
    }
}

private fun moveFile(source: File, target: File) {
    if (source.renameTo(target)) return
    source.copyTo(target, overwrite = true)
    source.delete()
}

private fun moveDirectory(source: File, target: File) {
    if (!source.exists()) throw IOException("missing directory $source")
    if (source.renameTo(target)) return
    source.copyRecursively(target, overwrite = true)
    if (!source.deleteRecursively()) {
        throw IOException("could not remove directory $source")
    }
}
