package com.inputinsync.app.ui.remote

import android.app.Application
import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.inputinsync.app.InputInSyncApplication
import com.inputinsync.app.data.ViewSettings
import com.inputinsync.app.net.HostAddress
import com.inputinsync.app.net.NotPairedException
import com.inputinsync.app.net.RemoteSession
import com.inputinsync.app.net.UpdateNeededException
import com.inputinsync.app.notification.RemoteNotification
import com.inputinsync.app.protocol.HostState
import com.inputinsync.app.protocol.Incoming
import com.inputinsync.app.protocol.Region
import com.inputinsync.app.protocol.RunningApp
import com.inputinsync.app.protocol.Wire
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

enum class Connection { CONNECTING, CONNECTED, RETRYING, NOT_PAIRED, UPDATE_NEEDED }

data class RemoteState(
    val connection: Connection = Connection.CONNECTING,
    val host: HostState? = null,
    val apps: List<RunningApp> = emptyList(),
    /** Modifiers held for the next keys. */
    val modifiers: Int = 0,
    /** The left button is held, to drag. */
    val dragging: Boolean = false,
)

data class ScreenImage(val image: ImageBitmap, val screenWidth: Int, val screenHeight: Int, val region: Region)

data class MirrorState(
    val picture: ScreenImage? = null,
    /** The last whole screen, shown behind a zoomed part until it catches up. */
    val backdrop: ScreenImage? = null,
    val pointer: Incoming.Pointer? = null,
    val unavailable: Boolean = false,
)

sealed interface RemoteEvent {
    data class LinkOpened(val opened: Boolean, val message: String) : RemoteEvent
    data class ClipboardReceived(val text: String) : RemoteEvent
}

class RemoteViewModel(application: Application) : AndroidViewModel(application) {
    private val container = (application as InputInSyncApplication).container

    private val _state = MutableStateFlow(RemoteState())
    val state = _state.asStateFlow()

    private val _mirror = MutableStateFlow(MirrorState())
    val mirror = _mirror.asStateFlow()

    private val _events = MutableSharedFlow<RemoteEvent>(extraBufferCapacity = 4)
    val events = _events.asSharedFlow()

    val view = container.store.view.stateIn(viewModelScope, SharingStarted.Eagerly, ViewSettings())

    fun setView(change: (ViewSettings) -> ViewSettings) {
        viewModelScope.launch { container.store.setView(change) }
    }

    /** The computer the notification is about, and whether it is connected. */
    private val shortcut = MutableStateFlow<Pair<String, Boolean>?>(null)

    /** Asked again after the notification permission is granted. */
    private val permission = MutableStateFlow(0)

    init {
        viewModelScope.launch {
            combine(shortcut, container.store.view, permission) { shortcut, view, _ -> shortcut to view.notification }
                .collect { (shortcut, wanted) ->
                    when {
                        !wanted -> RemoteNotification.cancel(getApplication())
                        shortcut != null -> RemoteNotification.show(getApplication(), shortcut.first, shortcut.second)
                    }
                }
        }
    }

    fun permissionChanged() = permission.update { it + 1 }

    /** The person disconnected, so there is nothing to go back to. */
    fun forget() {
        shortcut.value = null
        RemoteNotification.cancel(getApplication())
    }

    private var session: RemoteSession? = null
    private var firstPicture: Job? = null
    private var connection: Job? = null
    private var hostName: String? = null

    private var mirrorRequest: Triple<Boolean, Int, Region> = Triple(false, 960, Region.FULL)

    // Movement is sent in whole units; the rest waits for the next event.
    private var restX = 0f
    private var restY = 0f
    private var scrollX = 0f
    private var scrollY = 0f

    /** Connects, and reconnects until [stop]. */
    fun start(name: String) {
        if (hostName == name && connection?.isActive == true) return
        stop()
        if (hostName != name) _state.value = RemoteState()
        hostName = name
        connection = viewModelScope.launch { keepConnected(name) }
    }

    fun stop() {
        if (_state.value.dragging) drag(false)
        connection?.cancel()
        connection = null
        // Closed or in the background: the notification stays as the way back.
        shortcut.update { it?.copy(second = false) }
        session = null
        _mirror.value = MirrorState()
    }

    private suspend fun keepConnected(name: String) {
        var wait = FIRST_RETRY_MS
        while (true) {
            val host = container.store.find(name) ?: return
            val key = container.store.key(host)
            if (key == null) {
                _state.update { it.copy(connection = Connection.NOT_PAIRED) }
                return
            }
            try {
                val socket = container.client.openSession(host.addresses, key)
                container.store.setLastUsed(name)
                val open = RemoteSession(socket)
                session = open
                wait = FIRST_RETRY_MS
                _state.update { it.copy(connection = Connection.CONNECTED) }
                shortcut.value = name to true
                sendMirrorRequest()
                open.run(::receive)
            } catch (_: NotPairedException) {
                forget()
                _state.update { it.copy(connection = Connection.NOT_PAIRED) }
                return
            } catch (_: UpdateNeededException) {
                _state.update { it.copy(connection = Connection.UPDATE_NEEDED) }
                return
            } catch (_: IOException) {
                session = null
                shortcut.update { it?.copy(second = false) }
                _state.update { it.copy(connection = Connection.RETRYING, host = null, apps = emptyList(), dragging = false, modifiers = 0) }
                _mirror.value = MirrorState()
                findAgain(name, host.addresses)
                delay(wait)
                wait = (wait * 2).coerceAtMost(LAST_RETRY_MS)
            }
        }
    }

    /**
     * The computer may have a new address. Its announcements give it away, on the
     * local network and over Tailscale.
     */
    private suspend fun findAgain(name: String, known: List<HostAddress>) {
        val found = withTimeoutOrNull(SEARCH_MS) {
            container.discovery.hosts().first { it.name == name }
        }
        // The next connection proves that it really is that computer.
        if (found != null && found.address !in known) container.store.addAddress(name, found.address)
    }

    private suspend fun receive(message: Incoming) {
        when (message) {
            is Incoming.Host -> {
                val old = _state.value.host
                val moved = old == null || old.name != message.state.name
                _state.update {
                    if (moved) it.copy(host = message.state, apps = emptyList(), modifiers = 0) else it.copy(host = message.state)
                }
                // The last picture belongs to the computer just left.
                if (moved && old != null) {
                    _mirror.value = MirrorState()
                    restartMirror()
                }
            }
            is Incoming.Apps -> _state.update { it.copy(apps = message.apps) }
            is Incoming.Pointer -> _mirror.update { it.copy(pointer = message) }
            is Incoming.Frame -> show(message)
            is Incoming.Addresses -> hostName?.let { name ->
                container.store.setAddresses(name, message.addresses.mapNotNull(HostAddress::parse))
            }
            is Incoming.LinkResult -> _events.emit(RemoteEvent.LinkOpened(message.opened, message.message))
            is Incoming.Clipboard -> _events.emit(RemoteEvent.ClipboardReceived(message.text))
            else -> Unit
        }
    }

    private suspend fun show(frame: Incoming.Frame) {
        if (frame.width == 0) {
            _mirror.update { it.copy(picture = null, backdrop = null, unavailable = true) }
            return
        }
        if (frame.jpeg.isEmpty()) return
        val bitmap = withContext(Dispatchers.Default) {
            BitmapFactory.decodeByteArray(frame.jpeg, 0, frame.jpeg.size)
        }
        if (bitmap != null) {
            val picture = ScreenImage(bitmap.asImageBitmap(), frame.width, frame.height, frame.region)
            _mirror.update {
                val backdrop = if (frame.region == Region.FULL) picture else it.backdrop
                it.copy(picture = picture, backdrop = backdrop, unavailable = false)
            }
        }
        // Only now may the computer send another frame.
        send(Wire.frameAck())
    }

    private fun send(message: ByteArray) {
        session?.send(message)
    }

    fun mirror(enabled: Boolean, maxWidth: Int = 960, region: Region = Region.FULL) {
        val request = Triple(enabled, maxWidth, region)
        if (request == mirrorRequest) return
        val started = enabled && !mirrorRequest.first
        mirrorRequest = request
        sendMirrorRequest()
        if (!enabled) firstPicture?.cancel()
        if (started) awaitPicture()
    }

    /**
     * The computer sends a picture only when something changes, so one that went
     * missing would not come back on a still screen. Ask afresh until it shows.
     */
    private fun awaitPicture() {
        firstPicture?.cancel()
        firstPicture = viewModelScope.launch {
            while (mirrorRequest.first) {
                delay(PICTURE_WAIT_MS)
                if (_mirror.value.picture == null) restartMirror()
            }
        }
    }

    /** Switching off and on makes the computer send the whole picture again. */
    private fun restartMirror() {
        val (enabled, width, region) = mirrorRequest
        if (!enabled) return
        send(Wire.mirror(false, width, region))
        sendMirrorRequest()
    }

    private fun sendMirrorRequest() {
        val (enabled, width, region) = mirrorRequest
        send(Wire.mirror(enabled, width, region))
    }

    fun moveBy(dx: Float, dy: Float) {
        restX += dx
        restY += dy
        val x = restX.toInt()
        val y = restY.toInt()
        if (x == 0 && y == 0) return
        restX -= x
        restY -= y
        send(Wire.moveBy(x, y))
    }

    fun scroll(dx: Float, dy: Float) {
        scrollX += dx
        scrollY += dy
        val x = scrollX.toInt()
        val y = scrollY.toInt()
        if (x == 0 && y == 0) return
        scrollX -= x
        scrollY -= y
        send(Wire.wheel(x, y))
    }

    fun click(button: Int) {
        send(Wire.mouseButton(button, true))
        send(Wire.mouseButton(button, false))
    }

    fun clickAt(x: Float, y: Float, button: Int = 0) {
        send(Wire.moveTo(x, y))
        click(button)
    }

    fun drag(down: Boolean) {
        if (_state.value.dragging == down) return
        _state.update { it.copy(dragging = down) }
        send(Wire.mouseButton(0, down))
    }

    fun toggleModifier(bit: Int) = _state.update { it.copy(modifiers = it.modifiers xor bit) }

    fun releaseModifiers() = _state.update { it.copy(modifiers = 0) }

    fun tapKey(hid: Int) {
        val modifiers = _state.value.modifiers
        send(Wire.key(hid, modifiers, true))
        send(Wire.key(hid, modifiers, false))
    }

    /** Keeps the computer in step with what the phone's text field holds. */
    fun type(before: String, after: String) {
        val edit = typingEdit(before, after)
        repeat(edit.backspaces) {
            send(Wire.key(Hid.BACKSPACE, 0, true))
            send(Wire.key(Hid.BACKSPACE, 0, false))
        }
        edit.pieces.forEach { send(Wire.text(it)) }
    }

    fun switchDevice() = send(Wire.switchDevice())

    fun refreshApps() = send(Wire.appsRequest())

    fun activate(app: RunningApp) = send(Wire.activateApp(app.pid))

    fun hide(app: RunningApp) {
        send(Wire.appAction(app.pid, 1))
        // Shown at once; the next list from the computer confirms it.
        _state.update { state ->
            state.copy(apps = state.apps.map { if (it.pid == app.pid) it.copy(isHidden = true, isActive = false) else it })
        }
    }

    fun end(app: RunningApp) = send(Wire.appAction(app.pid, 2))

    fun openLink(url: String) = send(Wire.openLink(url))

    fun sendClipboard(text: String) = send(Wire.clipboard(false, text.take(MAX_CLIPBOARD)))

    fun fetchClipboard() = send(Wire.clipboard(true, ""))

    override fun onCleared() {
        stop()
    }

    private companion object {
        const val FIRST_RETRY_MS = 500L
        const val LAST_RETRY_MS = 8_000L
        const val SEARCH_MS = 3_500L
        const val PICTURE_WAIT_MS = 1_500L
        const val MAX_CLIPBOARD = 200_000
    }
}
