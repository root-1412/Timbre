package com.timbre.app

import com.timbre.app.core.HardwareProfile
import com.timbre.app.core.InstalledModel
import com.timbre.app.core.ModelCatalog
import com.timbre.app.core.ModelEntry
import com.timbre.app.core.Recommendation
import com.timbre.app.core.Recommender
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private class FakeDashboardSources(
    private val hardware: HardwareProfile,
    private val catalog: ModelCatalog,
    private val installed: MutableList<InstalledModel> = mutableListOf(),
) : DashboardSources {
    private val recommendations = Recommender.all(catalog, hardware).toMap()

    override suspend fun detectHardware(): HardwareProfile = hardware

    override suspend fun loadCatalog(): ModelCatalog = catalog

    override suspend fun listInstalled(): List<InstalledModel> = installed.toList()

    override suspend fun importModel(source: Any, entry: ModelEntry): InstalledModel {
        val model = InstalledModel(
            id = entry.id,
            name = entry.name,
            version = entry.version,
            task = entry.task,
            engine = entry.engine,
            files = emptyList(),
            installedAtUnix = 1,
        )
        installed.removeAll { it.id == model.id }
        installed += model
        return model
    }

    override suspend fun removeModel(id: String) {
        installed.removeAll { it.id == id }
    }
}

class DashboardControllerTest {
    private val hardware = HardwareProfile(
        arch = "arm64",
        cpuBrand = "test",
        physicalCores = 4,
        logicalCores = 8,
        totalRamMb = 8192,
        availableRamMb = 6000,
        freeDiskMb = 50_000,
        isLowRamDevice = false,
        neon = true,
    )

    private val entry = ModelEntry(
        id = "model",
        name = "Test Model",
        version = "1.0.0",
        task = "clean-media",
        engine = "onnx",
        downloadPage = "https://example.invalid/model",
    )

    private val catalog = ModelCatalog(models = listOf(entry))

    @Test
    fun refreshPopulatesHardwareTasksAndInstalled() = runBlocking {
        val sources = FakeDashboardSources(hardware, catalog)
        val holder = DashboardStateHolder(sources)

        holder.refresh()

        val state = holder.state.value
        assertTrue(!state.loading)
        assertEquals(hardware, state.hardware)
        assertEquals(catalog, state.catalog)
        assertEquals(1, state.tasks.size)
        assertTrue(state.installed.isEmpty())
    }

    @Test
    fun importAndRemoveUpdateInstalledListAndMessages() = runBlocking {
        val sources = FakeDashboardSources(hardware, catalog)
        val holder = DashboardStateHolder(sources)

        holder.importModel("source", entry)
        assertEquals(listOf("model"), holder.state.value.installed.map { it.id })
        assertEquals("Test Model is ready.", holder.state.value.message)
        assertNull(holder.state.value.busyMessage)

        holder.removeModel(holder.state.value.installed.single())
        assertTrue(holder.state.value.installed.isEmpty())
        assertEquals("Test Model removed.", holder.state.value.message)
    }

    @Test
    fun refreshFailureSurfacesCatalogMessage() = runBlocking {
        val failing = object : DashboardSources by FakeDashboardSources(hardware, catalog) {
            override suspend fun loadCatalog(): ModelCatalog = error("broken catalog")
        }
        val holder = DashboardStateHolder(failing)

        holder.refresh()

        assertTrue(!holder.state.value.loading)
        assertTrue(holder.state.value.message?.contains("broken catalog") == true)
    }
}
