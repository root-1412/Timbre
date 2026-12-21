package com.tafseel.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class ModelCatalogTest {
    private fun entryJson(id: String = "bandit-v2") = """
        {
          "id": "$id",
          "name": "Bandit v2",
          "task": "clean-media",
          "engine": "onnx",
          "download_page": "https://example.invalid/model",
          "files": []
        }
    """.trimIndent()

    @Test
    fun decodeCatalogAcceptsSchemaVersionOneWithModels() {
        val catalog = CatalogLoader.decode(
            """
            {
              "schema_version": 1,
              "models": [${entryJson()}]
            }
            """.trimIndent(),
        )

        assertEquals(1, catalog.schemaVersion)
        assertEquals("bandit-v2", catalog.models.single().id)
    }

    @Test
    fun decodeCatalogRejectsUnknownSchemaAndEmptyModels() {
        assertThrows(IllegalArgumentException::class.java) {
            CatalogLoader.decode(
                """
                {
                  "schema_version": 2,
                  "models": [${entryJson()}]
                }
                """.trimIndent(),
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            CatalogLoader.decode(
                """
                {
                  "schema_version": 1,
                  "models": []
                }
                """.trimIndent(),
            )
        }
    }
}
