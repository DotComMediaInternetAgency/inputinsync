package com.inputinsync.app.ui.devices

import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.inputinsync.app.R
import com.inputinsync.app.net.HostAddress

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DevicesScreen(
    pendingLink: String?,
    onOpen: (String) -> Unit,
    viewModel: DevicesViewModel = viewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    var adding by rememberSaveable { mutableStateOf(false) }
    var removing by rememberSaveable { mutableStateOf<String?>(null) }

    LaunchedEffect(state.justPaired) {
        state.justPaired?.let {
            viewModel.consumePaired()
            onOpen(it)
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.app_name)) },
                navigationIcon = {
                    Image(
                        painterResource(R.drawable.logo),
                        contentDescription = null,
                        modifier = Modifier.padding(horizontal = 12.dp).size(32.dp),
                    )
                },
            )
        },
        floatingActionButton = {
            ExtendedFloatingActionButton(
                onClick = { adding = true },
                icon = { Icon(Icons.Filled.Add, contentDescription = null) },
                text = { Text(stringResource(R.string.add_by_address)) },
            )
        },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding), contentAlignment = Alignment.TopCenter) {
            LazyColumn(
                // Keeps lines readable on tablets and unfolded phones.
                modifier = Modifier.widthIn(max = 640.dp).fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 96.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (pendingLink != null) {
                    item { Text(stringResource(R.string.link_waiting, pendingLink)) }
                }
                state.error?.let { error ->
                    item {
                        Card(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }) {
                            Text(error, Modifier.padding(16.dp), color = MaterialTheme.colorScheme.error)
                            TextButton(viewModel::dismissError, Modifier.align(Alignment.End)) {
                                Text(stringResource(R.string.dismiss))
                            }
                        }
                    }
                }
                if (state.paired.isNotEmpty()) {
                    item { Heading(stringResource(R.string.my_computers)) }
                    items(state.paired, key = { "paired:${it.name}" }) { host ->
                        HostCard(
                            name = host.name,
                            detail = "${osLabel(host.os)} · ${host.addresses.firstOrNull()?.host.orEmpty()}",
                            onClick = { onOpen(host.name) },
                        ) {
                            IconButton({ removing = host.name }) {
                                Icon(Icons.Filled.Delete, stringResource(R.string.remove_named, host.name))
                            }
                        }
                    }
                }
                item { Heading(stringResource(R.string.on_this_network)) }
                if (state.found.isEmpty()) {
                    item { Text(stringResource(R.string.searching_hint), color = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
                items(state.found, key = { "found:${it.name}" }) { host ->
                    HostCard(
                        name = host.name,
                        detail = "${osLabel(host.os)} · ${host.address.host}",
                        onClick = null,
                    ) {
                        Button({ viewModel.pair(host.address, host.name) }, enabled = state.waitingFor == null) {
                            Text(stringResource(R.string.connect))
                        }
                    }
                }
                item {
                    Text(
                        stringResource(R.string.security_note),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(top = 16.dp),
                    )
                }
            }
        }
    }

    state.waitingFor?.let { name ->
        AlertDialog(
            onDismissRequest = viewModel::cancelPairing,
            icon = { CircularProgressIndicator() },
            title = { Text(stringResource(R.string.approve_title, name)) },
            text = { Text(stringResource(R.string.approve_text)) },
            confirmButton = { TextButton(viewModel::cancelPairing) { Text(stringResource(R.string.cancel)) } },
        )
    }

    if (adding) {
        AddDialog(
            onDismiss = { adding = false },
            onAdd = {
                adding = false
                viewModel.pair(it, it.host)
            },
        )
    }

    removing?.let { name ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(stringResource(R.string.remove_named, name)) },
            text = { Text(stringResource(R.string.remove_text)) },
            confirmButton = {
                TextButton({
                    viewModel.remove(name)
                    removing = null
                }) { Text(stringResource(R.string.remove)) }
            },
            dismissButton = { TextButton({ removing = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable
private fun Heading(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(top = 8.dp).semantics { heading() },
    )
}

@Composable
private fun HostCard(name: String, detail: String, onClick: (() -> Unit)?, action: @Composable () -> Unit) {
    Card(if (onClick == null) Modifier.fillMaxWidth() else Modifier.fillMaxWidth().clickable(onClick = onClick)) {
        ListItem(
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            leadingContent = { Icon(Icons.Filled.Computer, contentDescription = null) },
            headlineContent = { Text(name) },
            supportingContent = { Text(detail) },
            trailingContent = { Row { action() } },
        )
    }
}

private fun osLabel(os: String) = when (os) {
    "macos" -> "macOS"
    "windows" -> "Windows"
    else -> os
}

@Composable
private fun AddDialog(onDismiss: () -> Unit, onAdd: (HostAddress) -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    val address = remember(text) { HostAddress.parse(text) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.add_by_address)) },
        text = {
            OutlinedTextField(
                value = text,
                onValueChange = { text = it },
                label = { Text(stringResource(R.string.address_label)) },
                supportingText = { Text(stringResource(R.string.address_hint)) },
                singleLine = true,
            )
        },
        confirmButton = {
            TextButton({ address?.let(onAdd) }, enabled = address != null) { Text(stringResource(R.string.connect)) }
        },
        dismissButton = { TextButton(onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
