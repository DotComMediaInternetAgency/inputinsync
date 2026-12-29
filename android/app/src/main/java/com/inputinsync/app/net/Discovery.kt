package com.inputinsync.app.net

import android.content.Context
import android.net.wifi.WifiManager
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetSocketAddress
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.launch
import org.json.JSONObject

data class FoundHost(val name: String, val os: String, val address: HostAddress)

/** Listens for the announcements computers broadcast on the local network. */
class Discovery(context: Context, private val io: CoroutineDispatcher = Dispatchers.IO) {
    private val wifi = context.applicationContext.getSystemService(WifiManager::class.java)

    fun hosts(): Flow<FoundHost> = callbackFlow {
        // Without this lock Android filters broadcasts out to save power.
        val lock = wifi.createMulticastLock("inputinsync").apply { setReferenceCounted(false) }
        val socket = runCatching {
            DatagramSocket(null).apply {
                reuseAddress = true
                bind(InetSocketAddress(PORT))
            }
        }.getOrNull()
        if (socket != null) {
            lock.acquire()
            launch {
                val packet = DatagramPacket(ByteArray(1024), 1024)
                while (!socket.isClosed) {
                    packet.length = packet.data.size
                    if (runCatching { socket.receive(packet) }.isFailure) break
                    parse(packet)?.let { trySend(it) }
                }
            }
        }
        awaitClose {
            socket?.close()
            if (lock.isHeld) lock.release()
        }
    }.flowOn(io)

    private fun parse(packet: DatagramPacket): FoundHost? = runCatching {
        val beacon = JSONObject(String(packet.data, 0, packet.length))
        FoundHost(
            name = beacon.getString("device_name"),
            os = beacon.getString("host_os"),
            address = HostAddress(packet.address.hostAddress!!, beacon.getInt("kvm_port")),
        )
    }.getOrNull()

    private companion object {
        const val PORT = 7446
    }
}
