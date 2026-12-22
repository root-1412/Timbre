package com.timbre.app.core

import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class CatalogAssetTest {
    @Test
    fun sharedCatalogAssetIsValidAndContainsCohereModels() {
        val file = File("../../../assets/catalog/models.json")
        assertTrue("shared catalog not found at ${file.absolutePath}", file.isFile)
        val catalog = CatalogLoader.decode(file.readText())
        val ids = catalog.models.map { it.id }
        assertTrue(ids.contains("cohere-transcribe-2-nano-q8"))
        assertTrue(ids.contains("cohere-transcribe-2-q5"))
        assertTrue(ids.none { it.startsWith("whisper-") })
    }
}
