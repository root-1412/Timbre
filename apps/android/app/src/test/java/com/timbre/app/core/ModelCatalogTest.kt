package com.timbre.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelCatalogTest {
    private fun entryJson(
        id: String = "bandit-v2",
        task: String = "clean-media",
        engine: String = "onnx",
        extra: String = "",
    ) = """
        {
          "id": "$id",
          "name": "Bandit v2",
          "task": "$task",
          "engine": "$engine",
          "download_page": "https://example.invalid/model",
          "files": []$extra
        }
    """.trimIndent()

    private fun requirementsJson(extra: String = "") = """
        "requirements": { $extra }
    """.trimIndent()

    @Test
    fun decodeCatalogAcceptsSchemaVersionZeroAndOneWithModels() {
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
        assertTrue(catalog.models.single().available)

        val legacy = CatalogLoader.decode(
            """
            {
              "schema_version": 0,
              "models": [${entryJson()}]
            }
            """.trimIndent(),
        )
        assertEquals(0, legacy.schemaVersion)
    }

    @Test
    fun decodeCatalogReadsExplicitAvailability() {
        val catalog = CatalogLoader.decode(
            """
            {
              "schema_version": 1,
              "models": [${entryJson(extra = """, "available": false""")}]
            }
            """.trimIndent(),
        )

        assertFalse(catalog.models.single().available)
        assertFalse(catalog.models.single().isActionable)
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

    @Test
    fun decodeCatalogRejectsUnknownTaskEngineAndCpuFeature() {
        assertThrows(IllegalArgumentException::class.java) {
            CatalogLoader.decode(
                """
                {
                  "schema_version": 1,
                  "models": [${entryJson(task = "made-up-task")}]
                }
                """.trimIndent(),
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            CatalogLoader.decode(
                """
                {
                  "schema_version": 1,
                  "models": [${entryJson(engine = "whisper")}]
                }
                """.trimIndent(),
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            CatalogLoader.decode(
                """
                {
                  "schema_version": 1,
                  "models": [${entryJson(extra = """, ${requirementsJson("""
                      "cpu_features": ["made-up-feature"]
                  """.trimIndent())}""")}]
                }
                """.trimIndent(),
            )
        }
    }
}
