package com.timbre.app

import android.app.Application
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.timbre.app.core.InstalledModel
import com.timbre.app.core.ModelEntry
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

class DashboardViewModel(application: Application) : AndroidViewModel(application) {
    private val holder = DashboardStateHolder(AndroidDashboardSources(application))
    val state: StateFlow<UiState> = holder.state

    init {
        refresh()
    }

    fun refresh() {
        viewModelScope.launch { holder.refresh() }
    }

    fun importModel(uri: Uri, entry: ModelEntry) {
        viewModelScope.launch { holder.importModel(uri, entry) }
    }

    fun removeModel(model: InstalledModel) {
        viewModelScope.launch { holder.removeModel(model) }
    }

    fun clearMessage() {
        holder.clearMessage()
    }
}
