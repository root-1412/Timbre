package com.tafseel.app.core

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.ByteArrayInputStream
import java.io.File

class ModelStoreHelpersTest {
    @get:Rule
    val temp = TemporaryFolder()

    @Test
    fun copyAndVerifyCopiesMatchingBytesAndReturnsHash() {
        val bytes = "hello model".toByteArray()
        val expectedHash = sha256Hex(bytes)
        val target = File(temp.root, "model.bin")

        val actualHash = copyAndVerify(ByteArrayInputStream(bytes), target, expectedHash)

        assertEquals(expectedHash, actualHash)
        assertArrayEquals(bytes, target.readBytes())
        assertFalse(File(temp.root, ".model.bin.tmp").exists())
    }

    @Test
    fun copyAndVerifyMismatchLeavesNoTargetOrTemp() {
        val target = File(temp.root, "model.bin")
        try {
            copyAndVerify(ByteArrayInputStream("tampered".toByteArray()), target, "0".repeat(64))
            fail("expected ModelImportException")
        } catch (_: ModelImportException) {
            // expected
        }

        assertFalse(target.exists())
        assertFalse(File(temp.root, ".model.bin.tmp").exists())
        assertTrue(temp.root.listFiles().orEmpty().isEmpty())
    }

    @Test
    fun swapModelDirectoryRestoresPreviousOnRecordFailure() {
        val modelsDir = temp.newFolder("models")
        val existing = File(modelsDir, "id").apply { mkdirs() }
        File(existing, "a.bin").writeText("old")
        val staging = File(modelsDir, "stage-id-1").apply { mkdirs() }
        File(staging, "b.bin").writeText("new")

        try {
            swapModelDirectory(modelsDir, "id", staging) {
                throw IllegalStateException("record failed")
            }
            fail("expected record failure")
        } catch (_: IllegalStateException) {
            // expected
        }

        val restored = File(modelsDir, "id")
        assertTrue(File(restored, "a.bin").exists())
        assertEquals("old", File(restored, "a.bin").readText())
        assertFalse(File(restored, "b.bin").exists())
        assertFalse(staging.exists())
        assertEquals(listOf("id"), modelsDir.listFiles().orEmpty().map { it.name })
    }

    @Test
    fun swapModelDirectoryRemovesNewDirectoryWhenNoPreviousAndRecordFails() {
        val modelsDir = temp.newFolder("models")
        val staging = File(modelsDir, "stage-id-3").apply { mkdirs() }
        File(staging, "b.bin").writeText("new")

        try {
            swapModelDirectory(modelsDir, "id", staging) {
                throw IllegalStateException("record failed")
            }
            fail("expected record failure")
        } catch (_: IllegalStateException) {
            // expected
        }

        assertFalse(File(modelsDir, "id").exists())
        assertFalse(staging.exists())
        assertTrue(modelsDir.listFiles().orEmpty().isEmpty())
    }

    @Test
    fun swapModelDirectoryRemovesStaleFilesOnSuccess() {
        val modelsDir = temp.newFolder("models")
        val existing = File(modelsDir, "id").apply { mkdirs() }
        File(existing, "a.bin").writeText("old")
        val staging = File(modelsDir, "stage-id-2").apply { mkdirs() }
        File(staging, "b.bin").writeText("new")
        var recorded = false

        swapModelDirectory(modelsDir, "id", staging) {
            recorded = true
        }

        assertTrue(recorded)
        val installed = File(modelsDir, "id")
        assertFalse(File(installed, "a.bin").exists())
        assertTrue(File(installed, "b.bin").exists())
        assertEquals("new", File(installed, "b.bin").readText())
        assertFalse(staging.exists())
        assertEquals(listOf("id"), modelsDir.listFiles().orEmpty().map { it.name })
    }

    private fun sha256Hex(bytes: ByteArray): String {
        val digest = java.security.MessageDigest.getInstance("SHA-256")
        return digest.digest(bytes).joinToString("") { "%02x".format(it) }
    }
}
