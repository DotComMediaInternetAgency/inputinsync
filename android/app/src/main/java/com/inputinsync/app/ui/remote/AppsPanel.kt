package com.inputinsync.app.ui.remote

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.inputinsync.app.R
import com.inputinsync.app.protocol.RunningApp
import kotlinx.coroutines.delay

/** The running apps: tap to switch, or hide and end them. */
@Composable
fun AppsPanel(apps: List<RunningApp>, windows: Boolean, viewModel: RemoteViewModel, modifier: Modifier = Modifier) {
    var filter by rememberSaveable { mutableStateOf("") }
    var ending by remember { mutableStateOf<RunningApp?>(null) }
    // Apps are also hidden and quit at the computer itself.
    LaunchedEffect(Unit) {
        while (true) {
            viewModel.refreshApps()
            delay(2_000)
        }
    }

    Column(modifier) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp)) {
            OutlinedTextField(
                filter,
                { filter = it },
                Modifier.weight(1f),
                placeholder = { Text(stringResource(R.string.search_apps)) },
                singleLine = true,
            )
            IconButton(viewModel::refreshApps) { Icon(Icons.Filled.Refresh, stringResource(R.string.refresh)) }
        }
        val shown = apps.filter { "${it.name} ${it.title}".contains(filter, ignoreCase = true) }
        LazyColumn(contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(shown, key = { it.pid }) { app ->
                Card(
                    Modifier.fillMaxWidth().clickable { viewModel.activate(app) }.semantics { selected = app.isActive },
                    colors = CardDefaults.cardColors(
                        containerColor = if (app.isActive) {
                            MaterialTheme.colorScheme.surfaceContainerHighest
                        } else {
                            MaterialTheme.colorScheme.surfaceContainer
                        },
                    ),
                ) {
                    ListItem(
                        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                        leadingContent = {
                            Box(Modifier.alpha(if (app.isHidden) 0.38f else 1f)) { AppIcon(app.iconPngBase64) }
                        },
                        headlineContent = { Text(app.name, maxLines = 1) },
                        supportingContent = {
                            val hidden = if (windows) R.string.app_minimized else R.string.app_hidden
                            Text(if (app.isHidden) stringResource(hidden) else app.title, maxLines = 1)
                        },
                        trailingContent = {
                            Row {
                                // Shows what the app is now; tapping changes it.
                                IconButton({ if (app.isHidden) viewModel.activate(app) else viewModel.hide(app) }) {
                                    val action = when {
                                        app.isHidden -> R.string.show_app
                                        windows -> R.string.minimize_app
                                        else -> R.string.hide_app
                                    }
                                    Icon(
                                        if (app.isHidden) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                                        stringResource(action, app.name),
                                        tint = if (app.isHidden) MaterialTheme.colorScheme.primary else LocalContentColor.current,
                                    )
                                }
                                IconButton({ ending = app }) {
                                    Icon(Icons.Filled.Close, stringResource(R.string.end_app, app.name), tint = MaterialTheme.colorScheme.error)
                                }
                            }
                        },
                    )
                }
            }
        }
    }

    ending?.let { app ->
        AlertDialog(
            onDismissRequest = { ending = null },
            title = { Text(stringResource(R.string.end_app, app.name)) },
            text = { Text(stringResource(R.string.end_app_warning)) },
            confirmButton = {
                TextButton({
                    viewModel.end(app)
                    ending = null
                }) { Text(stringResource(R.string.end_task)) }
            },
            dismissButton = { TextButton({ ending = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable
private fun AppIcon(base64: String?) {
    val icon = remember(base64) {
        base64?.let {
            runCatching {
                val bytes = Base64.decode(it, Base64.DEFAULT)
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
            }.getOrNull()
        }
    }
    if (icon != null) {
        Image(icon, contentDescription = null, modifier = Modifier.size(32.dp))
    } else {
        Icon(Icons.Filled.Apps, contentDescription = null, modifier = Modifier.size(32.dp))
    }
}
