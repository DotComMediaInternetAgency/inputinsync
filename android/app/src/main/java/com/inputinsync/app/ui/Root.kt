package com.inputinsync.app.ui

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.inputinsync.app.InputInSyncApplication
import com.inputinsync.app.ui.devices.DevicesScreen
import com.inputinsync.app.ui.remote.RemoteScreen

/** Two destinations: the list of computers, and the remote for one of them. */
@Composable
fun InputInSyncRoot(shared: ShareViewModel) {
    var openHost by rememberSaveable { mutableStateOf<String?>(null) }
    var started by rememberSaveable { mutableStateOf(false) }
    val store = (LocalContext.current.applicationContext as InputInSyncApplication).container.store
    // Opening the app goes straight back to the computer used last.
    LaunchedEffect(Unit) {
        if (!started) {
            openHost = store.lastUsed()
            started = true
        }
    }
    if (!started) return
    // The notification goes to its computer, wherever the app was.
    val asked by shared.host.collectAsStateWithLifecycle()
    LaunchedEffect(asked) {
        asked?.let {
            openHost = it
            shared.opened()
        }
    }
    val link by shared.link.collectAsStateWithLifecycle()
    val host = openHost

    if (host == null) {
        DevicesScreen(pendingLink = link, onOpen = { openHost = it })
    } else {
        BackHandler { openHost = null }
        RemoteScreen(
            hostName = host,
            pendingLink = link,
            onLinkSent = shared::consume,
            onClose = { openHost = null },
        )
    }
}
