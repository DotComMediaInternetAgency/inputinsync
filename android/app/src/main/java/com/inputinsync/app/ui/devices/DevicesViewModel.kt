package com.inputinsync.app.ui.devices

import android.app.Application
import android.os.Build
import android.provider.Settings
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.inputinsync.app.InputInSyncApplication
import com.inputinsync.app.R
import com.inputinsync.app.data.PairedHost
import com.inputinsync.app.net.FoundHost
import com.inputinsync.app.net.HostAddress
import com.inputinsync.app.net.PairingRefusedException
import com.inputinsync.app.net.UpdateNeededException
import com.inputinsync.app.notification.RemoteNotification
import java.io.IOException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.runningFold
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class DevicesState(
    val paired: List<PairedHost> = emptyList(),
    val found: List<FoundHost> = emptyList(),
    /** The computer whose approval is awaited. */
    val waitingFor: String? = null,
    val error: String? = null,
    /** Set once when pairing succeeds, so the remote can open. */
    val justPaired: String? = null,
)

private data class Pairing(val waitingFor: String? = null, val error: String? = null, val justPaired: String? = null)

class DevicesViewModel(application: Application) : AndroidViewModel(application) {
    private val container = (application as InputInSyncApplication).container
    private val pairing = MutableStateFlow(Pairing())
    private var attempt: Job? = null

    private val found = container.discovery.hosts()
        .runningFold(emptyMap<String, FoundHost>()) { seen, host -> seen + (host.name to host) }
        .onStart { emit(emptyMap()) }

    val state = combine(container.store.hosts, found, pairing) { paired, found, pairing ->
        val names = paired.map { it.name }.toSet()
        DevicesState(
            paired = paired,
            found = found.values.filterNot { it.name in names }.sortedBy { it.name },
            waitingFor = pairing.waitingFor,
            error = pairing.error,
            justPaired = pairing.justPaired,
        )
    }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), DevicesState())

    fun pair(address: HostAddress, label: String) {
        attempt?.cancel()
        pairing.value = Pairing(waitingFor = label)
        attempt = viewModelScope.launch {
            val app = getApplication<Application>()
            pairing.value = try {
                val metrics = app.resources.displayMetrics
                val ack = container.client.pair(
                    address,
                    deviceName(app),
                    "${metrics.widthPixels}x${metrics.heightPixels}",
                )
                container.store.add(ack.deviceName, ack.hostOs, address, checkNotNull(ack.secret))
                Pairing(justPaired = ack.deviceName)
            } catch (_: UpdateNeededException) {
                Pairing(error = app.getString(R.string.error_update_computer, label))
            } catch (error: PairingRefusedException) {
                Pairing(error = app.getString(R.string.error_refused, label, error.message))
            } catch (_: IOException) {
                Pairing(error = app.getString(R.string.error_unreachable, label))
            }
        }
    }

    fun cancelPairing() {
        attempt?.cancel()
        pairing.value = Pairing()
    }

    fun dismissError() = pairing.update { it.copy(error = null) }

    fun consumePaired() = pairing.update { it.copy(justPaired = null) }

    fun remove(name: String) {
        RemoteNotification.cancel(getApplication())
        viewModelScope.launch { container.store.remove(name) }
    }

    private fun deviceName(app: Application): String =
        Settings.Global.getString(app.contentResolver, Settings.Global.DEVICE_NAME)
            ?.takeIf { it.isNotBlank() }
            ?: Build.MODEL
}
