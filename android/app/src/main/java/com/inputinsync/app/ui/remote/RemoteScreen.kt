package com.inputinsync.app.ui.remote

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.Monitor
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Mouse
import androidx.compose.material.icons.filled.SwapHoriz
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfo
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.inputinsync.app.R
import com.inputinsync.app.notification.RemoteNotification

private enum class Mode { TRACKPAD, SCREEN, APPS }

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun RemoteScreen(
    hostName: String,
    pendingLink: String?,
    onLinkSent: () -> Unit,
    onClose: () -> Unit,
    viewModel: RemoteViewModel = viewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    var mode by rememberSaveable { mutableStateOf(Mode.TRACKPAD) }
    var typing by rememberSaveable { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    val settings by viewModel.view.collectAsStateWithLifecycle()
    var zoom by remember(hostName) { mutableStateOf(Zoom()) }
    val snackbar = remember { SnackbarHostState() }
    val context = LocalContext.current
    val view = LocalView.current
    val clipboard = remember(context) { context.getSystemService(ClipboardManager::class.java) }

    // The connection lives only while this screen is visible.
    val activity = LocalActivity.current
    LifecycleStartEffect(hostName) {
        viewModel.start(hostName)
        onStopOrDispose {
            // Rotating or unfolding the phone keeps the connection.
            if (activity?.isChangingConfigurations != true) viewModel.stop()
        }
    }
    DisposableEffect(view) {
        view.keepScreenOn = true
        onDispose { view.keepScreenOn = false }
    }
    LaunchedEffect(state.connection, pendingLink) {
        if (state.connection == Connection.CONNECTED && pendingLink != null) {
            viewModel.openLink(pendingLink)
            onLinkSent()
        }
    }
    val copied = stringResource(R.string.clipboard_copied)
    val empty = stringResource(R.string.clipboard_empty)
    LaunchedEffect(viewModel) {
        viewModel.events.collect { event ->
            when (event) {
                is RemoteEvent.LinkOpened -> snackbar.showSnackbar(event.message)
                is RemoteEvent.ClipboardReceived -> {
                    if (event.text.isNotEmpty()) {
                        clipboard.setPrimaryClip(ClipData.newPlainText("InputInSync", event.text))
                    }
                    snackbar.showSnackbar(if (event.text.isEmpty()) empty else copied)
                }
            }
        }
    }

    // Asked once connected, when what the notification is for is clear.
    val askNotification = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        viewModel.permissionChanged()
    }
    val wantsPermission = state.connection == Connection.CONNECTED && settings.notification
    LaunchedEffect(wantsPermission) {
        if (wantsPermission && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            !RemoteNotification.allowed(context)
        ) {
            askNotification.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    val host = state.host
    val os = host?.os ?: "macos"
    val adaptive = NavigationSuiteScaffoldDefaults.calculateFromAdaptiveInfo(currentWindowAdaptiveInfo())

    NavigationSuiteScaffold(
        layoutType = if (WindowInsets.isImeVisible) NavigationSuiteType.None else adaptive,
        navigationSuiteItems = {
            listOf(
                Triple(Mode.TRACKPAD, Icons.Filled.Mouse, R.string.tab_trackpad),
                Triple(Mode.SCREEN, Icons.Filled.Monitor, R.string.tab_screen),
                Triple(Mode.APPS, Icons.Filled.Apps, R.string.tab_apps),
            ).forEach { (item, icon, label) ->
                item(
                    selected = mode == item,
                    onClick = { mode = item },
                    icon = { Icon(icon, contentDescription = null) },
                    label = { Text(stringResource(label)) },
                )
            }
        },
    ) {
        Scaffold(
            snackbarHost = { SnackbarHost(snackbar) },
            topBar = {
                TopAppBar(
                    title = {
                        Column {
                            Text(host?.name ?: hostName, maxLines = 1, style = MaterialTheme.typography.titleMedium)
                            Text(
                                statusText(state.connection, os),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                            )
                        }
                    },
                    navigationIcon = {
                        IconButton({
                            viewModel.forget()
                            onClose()
                        }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.disconnect))
                        }
                    },
                    actions = {
                        IconButton(viewModel::switchDevice, enabled = host?.switchTo != null) {
                            Icon(
                                Icons.Filled.SwapHoriz,
                                host?.switchTo?.let { stringResource(R.string.switch_to, it) }
                                    ?: stringResource(R.string.no_other_computer),
                            )
                        }
                        IconButton({ menu = true }) { Icon(Icons.Filled.MoreVert, stringResource(R.string.more)) }
                        DropdownMenu(menu, { menu = false }) {
                            if (mode == Mode.SCREEN) {
                                Option(R.string.direct_touch, settings.directTouch) {
                                    viewModel.setView { it.copy(directTouch = !it.directTouch) }
                                }
                                Option(R.string.follow_pointer, settings.follow) {
                                    viewModel.setView { it.copy(follow = !it.follow) }
                                }
                                Option(R.string.fill_screen, settings.fill) {
                                    viewModel.setView { it.copy(fill = !it.fill) }
                                }
                                Option(R.string.data_saver, settings.dataSaver) {
                                    viewModel.setView { it.copy(dataSaver = !it.dataSaver) }
                                }
                                if (zoom.scale > 1f) {
                                    DropdownMenuItem(
                                        text = { Text(stringResource(R.string.reset_zoom, zoom.scale)) },
                                        onClick = {
                                            menu = false
                                            zoom = Zoom()
                                            viewModel.setView { it.copy(fill = false) }
                                        },
                                    )
                                }
                                HorizontalDivider()
                            }
                            Option(R.string.notification_shortcut, settings.notification) {
                                viewModel.setView { it.copy(notification = !it.notification) }
                            }
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.clipboard_send)) },
                                onClick = {
                                    menu = false
                                    val text = clipboard.primaryClip?.takeIf { it.itemCount > 0 }
                                        ?.getItemAt(0)?.coerceToText(context)?.toString()
                                    if (!text.isNullOrEmpty()) viewModel.sendClipboard(text)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.clipboard_get)) },
                                onClick = {
                                    menu = false
                                    viewModel.fetchClipboard()
                                },
                            )
                        }
                    },
                )
            },
        ) { padding ->
            Column(
                Modifier.fillMaxSize().padding(padding).consumeWindowInsets(padding).imePadding(),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    val panel = Modifier.fillMaxSize()
                    when (mode) {
                        Mode.TRACKPAD -> TrackpadPanel(state.dragging, viewModel, panel)
                        Mode.SCREEN -> MirrorPanel(viewModel, host?.name ?: hostName, os, zoom, { zoom = it }, panel)
                        Mode.APPS -> AppsPanel(state.apps, os == "windows", viewModel, panel)
                    }
                    // Float over the panel, in reach of the thumb holding the phone.
                    if (mode != Mode.APPS) {
                        Row(
                            Modifier.align(Alignment.BottomEnd).padding(12.dp),
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            SmallFloatingActionButton(
                                onClick = { typing = !typing },
                                containerColor = if (typing) {
                                    MaterialTheme.colorScheme.primary
                                } else {
                                    MaterialTheme.colorScheme.primaryContainer
                                },
                                modifier = Modifier.semantics { toggleableState = ToggleableState(typing) },
                            ) {
                                Icon(Icons.Filled.Keyboard, stringResource(R.string.keyboard))
                            }
                            SmallFloatingActionButton(
                                onClick = { viewModel.setView { it.copy(controlsHidden = !it.controlsHidden) } },
                            ) {
                                Icon(
                                    if (settings.controlsHidden) Icons.Filled.KeyboardArrowUp else Icons.Filled.KeyboardArrowDown,
                                    stringResource(if (settings.controlsHidden) R.string.show_controls else R.string.hide_controls),
                                )
                            }
                        }
                    }
                }
                if (mode != Mode.APPS && typing) TypingBar(state.modifiers, viewModel)
                if (mode != Mode.APPS && !settings.controlsHidden) {
                    MouseRow(state.dragging, viewModel)
                    KeyRow(os, state.modifiers, viewModel)
                }
            }
        }
    }
}

/** A menu entry that is on or off. */
@Composable
private fun Option(label: Int, checked: Boolean, onToggle: () -> Unit) {
    DropdownMenuItem(
        text = { Text(stringResource(label)) },
        onClick = onToggle,
        trailingIcon = { if (checked) Icon(Icons.Filled.Check, contentDescription = null) },
        modifier = Modifier.semantics { toggleableState = ToggleableState(checked) },
    )
}

@Composable
private fun statusText(connection: Connection, os: String): String = when (connection) {
    Connection.CONNECTING -> stringResource(R.string.status_connecting)
    Connection.CONNECTED -> stringResource(R.string.status_connected, if (os == "windows") "Windows" else "macOS")
    Connection.RETRYING -> stringResource(R.string.status_retrying)
    Connection.NOT_PAIRED -> stringResource(R.string.status_not_paired)
    Connection.UPDATE_NEEDED -> stringResource(R.string.status_update_needed)
}

@Composable
private fun TrackpadPanel(dragging: Boolean, viewModel: RemoteViewModel, modifier: Modifier) {
    val haptics = LocalHapticFeedback.current
    val actions = remember(viewModel) {
        object : TrackpadActions {
            override fun move(dx: Float, dy: Float) = viewModel.moveBy(dx, dy)
            override fun scroll(dx: Float, dy: Float) = viewModel.scroll(dx, dy)
            override fun click(button: Int) = viewModel.click(button)
            override fun drag(down: Boolean) = viewModel.drag(down)
        }
    }
    val description = stringResource(R.string.trackpad_hint)
    Box(
        modifier
            .padding(horizontal = 8.dp)
            .background(MaterialTheme.colorScheme.surfaceContainer, RoundedCornerShape(16.dp))
            .trackpad(actions) { haptics.performHapticFeedback(HapticFeedbackType.LongPress) }
            .semantics { liveRegion = LiveRegionMode.Polite },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            if (dragging) stringResource(R.string.dragging) else description,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(24.dp),
        )
    }
}
