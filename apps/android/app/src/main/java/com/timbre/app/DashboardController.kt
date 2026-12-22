package com.timbre.app

import android.app.Application
import android.net.Uri
import com.timbre.app.core.CatalogLoader
import com.timbre.app.core.HardwareProbe
import com.timbre.app.core.HardwareProfile
import com.timbre.app.core.InstalledModel
import com.timbre.app.core.ModelCatalog
import com.timbre.app.core.ModelEntry
import com.timbre.app.core.ModelStore
import com.timbre.app.core.Recommendation
import com.timbre.app.core.Recommender
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withContext

data class UiState(
    val loading: Boolean = true,
    val hardware: HardwareProfile? = null,
    val catalog: ModelCatalog? = null,
    val tasks: List<Pair<String, List<Recommendation>>> = emptyList(),
    val installed: List<InstalledModel> = emptyList(),
    val busyMessage: String? = null,
    val message: String? = null,
)

interface DashboardSources {
    suspend fun detectHardware(): HardwareProfile
    suspend fun loadCatalog(): ModelCatalog
    suspend fun listInstalled(): List<InstalledModel>
    suspend fun importModel(source: Any, entry: ModelEntry): InstalledModel
    suspend fun removeModel(id: String)
}

class AndroidDashboardSources(private val application: Application) : DashboardSources {
    private fun store() = ModelStore(application)

    override suspend fun detectHardware(): HardwareProfile =
        withContext(Dispatchers.IO) { HardwareProbe.detect(application) }

    override suspend fun loadCatalog(): ModelCatalog =
        withContext(Dispatchers.IO) { CatalogLoader.load(application) }

    override suspend fun listInstalled(): List<InstalledModel> =
        withContext(Dispatchers.IO) { store().list() }

    override suspend fun importModel(source: Any, entry: ModelEntry): InstalledModel =
        withContext(Dispatchers.IO) { store().import(source as Uri, entry) }

    override suspend fun removeModel(id: String) =
        withContext(Dispatchers.IO) { store().remove(id) }
}

class DashboardStateHolder(private val sources: DashboardSources) {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    suspend fun refresh() {
        _state.update { it.copy(loading = true) }
        try {
            val hardware = sources.detectHardware()
            val catalog = sources.loadCatalog()
            val tasks = withContext(Dispatchers.Default) { Recommender.all(catalog, hardware) }
            val installed = sources.listInstalled()
            _state.update {
                it.copy(
                    loading = false,
                    hardware = hardware,
                    catalog = catalog,
                    tasks = tasks,
                    installed = installed,
                )
            }
        } catch (error: Exception) {
            _state.update {
                it.copy(
                    loading = false,
                    message = "Could not load the catalog: ${error.message}",
                )
            }
        }
    }

    suspend fun importModel(source: Any, entry: ModelEntry) {
        _state.update { it.copy(busyMessage = "Verifying ${entry.name}…") }
        try {
            val installed = sources.importModel(source, entry)
            val list = sources.listInstalled()
            _state.update {
                it.copy(
                    installed = list,
                    busyMessage = null,
                    message = "${installed.name} is ready.",
                )
            }
        } catch (error: Exception) {
            _state.update {
                it.copy(
                    busyMessage = null,
                    message = error.message ?: "Import failed",
                )
            }
        }
    }

    suspend fun removeModel(model: InstalledModel) {
        _state.update { it.copy(busyMessage = "Removing ${model.name}…") }
        try {
            sources.removeModel(model.id)
            val list = sources.listInstalled()
            _state.update {
                it.copy(
                    installed = list,
                    busyMessage = null,
                    message = "${model.name} removed.",
                )
            }
        } catch (error: Exception) {
            _state.update {
                it.copy(
                    busyMessage = null,
                    message = error.message ?: "Remove failed",
                )
            }
        }
    }

    fun clearMessage() {
        _state.update { it.copy(message = null) }
    }
}
