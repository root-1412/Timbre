@file:OptIn(ExperimentalLayoutApi::class)

package com.timbre.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.timbre.app.DashboardViewModel
import com.timbre.app.core.HardwareProfile
import com.timbre.app.core.InstalledModel
import com.timbre.app.core.ModelEntry
import com.timbre.app.core.Recommendation
import com.timbre.app.core.Tasks
import com.timbre.app.core.Verdict
import com.timbre.app.core.formatMb
import com.timbre.app.core.formatMinutes

@Composable
fun TimbreApp(viewModel: DashboardViewModel = viewModel()) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val snackbar = remember { SnackbarHostState() }
    var pendingModel by remember { mutableStateOf<ModelEntry?>(null) }

    val openFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        val model = pendingModel
        pendingModel = null
        if (uri != null && model != null) viewModel.importModel(uri, model)
    }
    val openTree = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        val model = pendingModel
        pendingModel = null
        if (uri != null && model != null) viewModel.importModel(uri, model)
    }

    LaunchedEffect(state.message) {
        state.message?.let { message ->
            snackbar.showSnackbar(message)
            viewModel.clearMessage()
        }
    }

    Scaffold(
        containerColor = Background,
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = { TopBar(onRefresh = viewModel::refresh) },
    ) { padding ->
        Box(
            Modifier
                .fillMaxSize()
                .padding(padding),
        ) {
            if (state.loading) {
                CircularProgressIndicator(
                    modifier = Modifier.align(Alignment.Center),
                    color = Mint,
                )
            } else {
                LazyColumn(
                    contentPadding = PaddingValues(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    item { DeviceCard(state.hardware) }
                    item {
                        SectionHeading(
                            title = "Recommended for this device",
                            subtitle = "Models are optional. Timbre suggests the best fit; you install what you choose.",
                        )
                    }
                    items(state.tasks, key = { it.first }) { (task, recommendations) ->
                        TaskCard(
                            task = task,
                            recommendations = recommendations,
                            onOpenPage = { url -> openUrl(context, url) },
                            onAddModel = { model ->
                                pendingModel = model
                                if (model.files.size > 1) {
                                    openTree.launch(null)
                                } else {
                                    openFile.launch(arrayOf("*/*"))
                                }
                            },
                        )
                    }
                    item { InstalledSection(state.installed, onRemove = viewModel::removeModel) }
                    item {
                        Text(
                            "No telemetry. Audio and models stay on this device.",
                            color = Muted,
                            fontSize = 11.sp,
                            modifier = Modifier.padding(vertical = 8.dp),
                        )
                    }
                }
            }

            state.busyMessage?.let { message -> BusyOverlay(message) }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TopBar(onRefresh: () -> Unit) {
    TopAppBar(
        colors = TopAppBarDefaults.topAppBarColors(
            containerColor = Background,
            titleContentColor = Text,
            actionIconContentColor = Muted,
        ),
        title = {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                BrandMark()
                Column {
                    Text("Timbre", fontWeight = FontWeight.SemiBold, fontSize = 18.sp)
                    Text(
                        "Local audio studio · bring your own model",
                        color = Muted,
                        fontSize = 10.sp,
                    )
                }
            }
        },
        actions = {
            IconButton(onClick = onRefresh) {
                Icon(Icons.Default.Refresh, contentDescription = "Refresh")
            }
        },
    )
}

@Composable
private fun BrandMark() {
    Row(
        modifier = Modifier
            .size(36.dp)
            .background(Panel, RoundedCornerShape(10.dp))
            .padding(7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        listOf(10, 18, 24, 14, 8).forEach { barHeight ->
            Box(
                Modifier
                    .width(3.dp)
                    .height(barHeight.dp)
                    .background(Mint, RoundedCornerShape(2.dp)),
            )
        }
    }
}

@Composable
private fun DeviceCard(hardware: HardwareProfile?) {
    if (hardware == null) return
    Card(
        colors = CardDefaults.cardColors(containerColor = Panel),
        border = BorderStroke(1.dp, Line),
        shape = RoundedCornerShape(18.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            Modifier.padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("This device", fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
                Text("${hardware.os} · ${hardware.arch}", color = Muted, fontSize = 11.sp)
            }
            StatRow("CPU", hardware.cpuBrand)
            StatRow(
                "Memory",
                "${formatMb(hardware.totalRamMb)} total · ${formatMb(hardware.availableRamMb)} free",
            )
            StatRow("Cores", "${hardware.logicalCores} logical")
            StatRow(
                "Disk",
                hardware.freeDiskMb?.let { "${formatMb(it)} free" } ?: "disk space unknown",
            )
            StatRow("Features", if (hardware.neon) "NEON" else "baseline")
            if (hardware.isLowRamDevice) {
                Text(
                    "Low-RAM device: lighter models are preferred.",
                    color = Amber,
                    fontSize = 12.sp,
                )
            }
        }
    }
}

@Composable
private fun StatRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            label,
            color = Muted,
            fontSize = 11.sp,
            modifier = Modifier.width(72.dp),
        )
        Text(
            value,
            fontSize = 12.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun SectionHeading(title: String, subtitle: String) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(title, fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
        Text(subtitle, color = Muted, fontSize = 12.sp)
    }
}

@Composable
private fun TaskCard(
    task: String,
    recommendations: List<Recommendation>,
    onOpenPage: (String) -> Unit,
    onAddModel: (ModelEntry) -> Unit,
) {
    val best = recommendations.firstOrNull { it.usable }
    var showAlternatives by remember { mutableStateOf(false) }

    Card(
        colors = CardDefaults.cardColors(containerColor = Panel),
        border = BorderStroke(1.dp, Line),
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.Top,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(Tasks.title(task), fontWeight = FontWeight.SemiBold, fontSize = 16.sp)
                    Text(Tasks.subtitle(task), color = Muted, fontSize = 12.sp)
                }
                if (best != null) {
                    VerdictBadge(best.verdict)
                } else {
                    VerdictBadge(Verdict.NotRecommended)
                }
            }

            if (best == null) {
                Text(
                    recommendations.firstOrNull()?.reasons?.firstOrNull()
                        ?: "No model in the catalog fits this device.",
                    color = Muted,
                    fontSize = 13.sp,
                )
                return@Column
            }

            val model = best.model
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(Modifier.weight(1f), verticalAlignment = Alignment.Bottom) {
                    Text(
                        model.name,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 15.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(model.version, color = Muted, fontSize = 10.sp)
                }
                Text(
                    "${model.totalSizeMb} MB",
                    color = Muted,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }

            Text(model.description, color = Muted, fontSize = 12.sp)

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Chip("${formatMb(model.requirements.minRamMb)} RAM")
                Chip(model.license)
                if (model.requirements.estimatedRtf > 0f) {
                    Chip("${formatMinutes(model.requirements.estimatedRtf)} / 4-min file")
                }
                if (model.files.size > 1) Chip("${model.files.size} files")
            }

            best.warnings.forEach { warning ->
                Text(warning, color = Amber, fontSize = 11.sp)
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(
                    onClick = { onOpenPage(model.downloadPage) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = Mint,
                        contentColor = Color(0xFF04231A),
                    ),
                ) { Text("Open install page") }
                OutlinedButton(
                    onClick = { onAddModel(model) },
                    border = BorderStroke(1.dp, Line),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = Text),
                ) {
                    Text(if (model.files.size > 1) "Add model folder" else "Add model file")
                }
            }

            if (model.files.size > 1) {
                Text(
                    "Download all files into one folder, then select that folder.",
                    color = Muted,
                    fontSize = 11.sp,
                )
            }

            val alternatives = recommendations.filter { it !== best && it.usable }
            if (alternatives.isNotEmpty()) {
                TextButton(
                    onClick = { showAlternatives = !showAlternatives },
                    contentPadding = PaddingValues(0.dp),
                ) {
                    Text(
                        if (showAlternatives) "Hide options" else "Other options (${alternatives.size})",
                        color = Muted,
                        fontSize = 11.sp,
                    )
                }
                if (showAlternatives) {
                    alternatives.forEach { alternative ->
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(alternative.model.name, fontSize = 12.sp)
                                Text(
                                    "${alternative.model.totalSizeMb} MB · ${alternative.model.license}",
                                    color = Muted,
                                    fontSize = 10.sp,
                                )
                            }
                            VerdictBadge(alternative.verdict)
                            TextButton(onClick = { onOpenPage(alternative.model.downloadPage) }) {
                                Text("Get", color = Mint, fontSize = 12.sp)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun VerdictBadge(verdict: Verdict) {
    val tone = toneFor(verdict)
    Surface(
        color = tone.copy(alpha = 0.10f),
        border = BorderStroke(1.dp, tone.copy(alpha = 0.35f)),
        shape = RoundedCornerShape(999.dp),
    ) {
        Text(
            verdict.label,
            color = tone,
            fontSize = 10.sp,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}

private fun toneFor(verdict: Verdict): Color = when (verdict) {
    Verdict.Recommended -> Mint
    Verdict.Fastest -> Blue
    Verdict.BestQuality -> Violet
    Verdict.Compatible -> Muted
    Verdict.NotRecommended -> Red
}

@Composable
private fun Chip(text: String) {
    Surface(
        color = Panel2,
        border = BorderStroke(1.dp, Line),
        shape = RoundedCornerShape(999.dp),
    ) {
        Text(
            text,
            color = Muted,
            fontSize = 10.sp,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}

@Composable
private fun InstalledSection(
    installed: List<InstalledModel>,
    onRemove: (InstalledModel) -> Unit,
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = Panel),
        border = BorderStroke(1.dp, Line),
        shape = RoundedCornerShape(18.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Installed models", fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
                Text(
                    if (installed.isEmpty()) "none yet" else "${installed.size} installed",
                    color = Muted,
                    fontSize = 11.sp,
                )
            }
            if (installed.isEmpty()) {
                Text(
                    "No models yet. Pick a recommendation above and add the downloaded file.",
                    color = Muted,
                    fontSize = 13.sp,
                )
            } else {
                installed.forEach { model ->
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text(model.name, fontWeight = FontWeight.Medium, fontSize = 13.sp)
                            Text(
                                "${model.task} · ${model.files.size} file${if (model.files.size == 1) "" else "s"} · ${model.engine}",
                                color = Muted,
                                fontSize = 10.sp,
                            )
                        }
                        TextButton(onClick = { onRemove(model) }) {
                            Text("Remove", color = Red, fontSize = 11.sp)
                        }
                    }
                    HorizontalDivider(color = Line)
                }
            }
        }
    }
}

@Composable
private fun BusyOverlay(message: String) {
    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.62f)),
        contentAlignment = Alignment.Center,
    ) {
        Card(
            colors = CardDefaults.cardColors(containerColor = Panel),
            border = BorderStroke(1.dp, Line),
            shape = RoundedCornerShape(14.dp),
        ) {
            Row(
                Modifier.padding(20.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(22.dp),
                    color = Mint,
                    strokeWidth = 2.dp,
                )
                Text(message, fontSize = 13.sp, color = Text)
            }
        }
    }
}

private fun openUrl(context: Context, url: String) {
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (_: Exception) {
        Toast.makeText(context, "Could not open the browser", Toast.LENGTH_SHORT).show()
    }
}
