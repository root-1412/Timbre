package com.timbre.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class ModelIndexFileTest {
    @get:Rule
    val temp = TemporaryFolder()

    private fun installed(id: String, version: String = "1.0.0") = InstalledModel(
        id = id,
        name = id,
        version = version,
        task = "clean-media",
        engine = "onnx",
        files = emptyList(),
        installedAtUnix = 1,
    )

    @Test
    fun upsertListAndRemoveRoundTrip() {
        val root = File(temp.root, "store")
        val index = ModelIndexFile(root)

        index.upsert(installed("one"))
        index.upsert(installed("two"))
        assertEquals(listOf("one", "two"), index.list().map { it.id })
        assertTrue(index.contains("one"))

        index.upsert(installed("one", version = "2.0.0"))
        assertEquals(2, index.list().size)
        assertEquals("2.0.0", index.list().first { it.id == "one" }.version)

        index.remove("one")
        assertEquals(listOf("two"), index.list().map { it.id })
        assertFalse(index.contains("one"))
        assertTrue(File(root, "installed.json").isFile)
    }
}
