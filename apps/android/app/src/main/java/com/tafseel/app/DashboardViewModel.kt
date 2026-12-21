package com.tafseel.app

import android.app.Application
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.tafseel.app.core.CatalogLoader
import com.tafseel.app.core.HardwareProbe
import com.tafseel.app.core.HardwareProfile
import com.tafseel.app.core.InstalledModel
import com.tafseel.app.core.ModelCatalog
import com.tafseel.app.core.ModelEntry
import com.tafseel.app.core.ModelStore
import com.tafseel.app.core.Recommendation
import com.tafseel.app.core.Recommender
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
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

class DashboardViewModel(application: Application) : AndroidViewModel(application) {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    private fun store() = ModelStore(getApplication())

    init {
        refresh()
    }

    fun refresh() {
        viewModelScope.launch {
            _state.update { it.copy(loading = true) }
            try {
                val hardware = withContext(Dispatchers.IO) { HardwareProbe.detect(getApplication()) }
                val catalog = withContext(Dispatchers.IO) { CatalogLoader.load(getApplication()) }
                val tasks = withContext(Dispatchers.Default) { Recommender.all(catalog, hardware) }
                val installed = withContext(Dispatchers.IO) { store().list() }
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
    }

    fun importModel(uri: Uri, entry: ModelEntry) {
        viewModelScope.launch {
            _state.update { it.copy(busyMessage = "Verifying ${entry.name}…") }
            try {
                val installed = withContext(Dispatchers.IO) { store().import(uri, entry) }
                val list = withContext(Dispatchers.IO) { store().list() }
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
    }

    fun removeModel(model: InstalledModel) {
        viewModelScope.launch {
            _state.update { it.copy(busyMessage = "Removing ${model.name}…") }
            try {
                withContext(Dispatchers.IO) { store().remove(model.id) }
                val list = withContext(Dispatchers.IO) { store().list() }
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
    }

    fun clearMessage() {
        _state.update { it.copy(message = null) }
    }
}
