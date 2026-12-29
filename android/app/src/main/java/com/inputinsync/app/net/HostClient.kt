package com.inputinsync.app.net

import com.inputinsync.app.protocol.Auth
import com.inputinsync.app.protocol.Incoming
import com.inputinsync.app.protocol.PairAck
import com.inputinsync.app.protocol.Wire
import java.io.IOException
import java.security.SecureRandom
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The computer no longer accepts this phone's key. */
class NotPairedException : IOException("not paired")

/** The computer runs a version without phone remote support. */
class UpdateNeededException : IOException("update needed")

/** Pairing was refused, with the computer's reason. */
class PairingRefusedException(reason: String) : IOException(reason)

/** One-off requests and the start of a session. */
class HostClient(private val io: CoroutineDispatcher = Dispatchers.IO) {

    /** Asks the person at the computer to approve this phone, and returns the key. */
    suspend fun pair(address: HostAddress, deviceName: String, resolution: String): PairAck {
        // An older version would pair a phone as a computer, so ask first.
        val probe = hello(address, Wire.pairHello(deviceName, resolution, false), PROBE_TIMEOUT)
        if (!probe.remote) throw UpdateNeededException()
        val ack = hello(address, Wire.pairHello(deviceName, resolution, true), APPROVAL_TIMEOUT)
        if (!ack.accepted || ack.secret == null) throw PairingRefusedException(ack.message)
        return ack
    }

    private suspend fun hello(address: HostAddress, message: ByteArray, readTimeout: Int): PairAck =
        cancellable { socket ->
            socket.connect(address, CONNECT_TIMEOUT, readTimeout)
            socket.write(message)
            (Wire.decode(socket.read(MAX_HELLO)) as? Incoming.Ack)?.ack
                ?: throw IOException("unexpected answer")
        }

    /**
     * Tries each address in turn, such as the LAN one and then Tailscale's.
     * A computer that refuses the key settles it only after all have been tried,
     * because an address may belong to someone else on another network.
     */
    suspend fun openSession(addresses: List<HostAddress>, key: String): FramedSocket {
        var refusal: IOException? = null
        var failure = IOException("no known address")
        for (address in addresses) {
            try {
                return openSession(address, key)
            } catch (error: NotPairedException) {
                refusal = error
            } catch (error: UpdateNeededException) {
                refusal = error
            } catch (error: IOException) {
                failure = error
            }
        }
        throw refusal ?: failure
    }

    /** Opens an authenticated remote session; the caller closes the socket. */
    suspend fun openSession(address: HostAddress, key: String): FramedSocket {
        val socket = FramedSocket()
        try {
            return cancellable(socket, closeAfter = false) {
                it.connect(address, CONNECT_TIMEOUT, CONNECT_TIMEOUT)
                authenticate(it, key)
                it.write(Wire.remoteSession())
                it
            }
        } catch (error: Throwable) {
            socket.close()
            throw error
        }
    }

    private fun authenticate(socket: FramedSocket, key: String) {
        socket.write(Wire.authHello())
        val challenge = Wire.decode(socket.read(MAX_AUTH)) as? Incoming.AuthChallenge
            ?: throw UpdateNeededException()
        val nonce = ByteArray(32).also { SecureRandom().nextBytes(it) }
        socket.write(Wire.authProof(nonce, Auth.clientProof(key, challenge.nonce, nonce)))
        val result = Wire.decode(socket.read(MAX_AUTH)) as? Incoming.AuthResult
            ?: throw IOException("unexpected answer")
        if (!result.accepted || !Auth.verifyServer(key, challenge.nonce, nonce, result.mac)) {
            throw NotPairedException()
        }
    }

    /** Runs blocking socket work that cancelling the coroutine interrupts. */
    private suspend fun <T> cancellable(
        socket: FramedSocket = FramedSocket(),
        closeAfter: Boolean = true,
        work: (FramedSocket) -> T,
    ): T = withContext(io) {
        coroutineScope {
            // Closing the socket is what unblocks a read; on pairing it also
            // withdraws the question on the computer.
            var finished = false
            val onCancel = launch(start = CoroutineStart.UNDISPATCHED) {
                try {
                    awaitCancellation()
                } finally {
                    if (!finished) socket.close()
                }
            }
            try {
                work(socket)
            } catch (error: IOException) {
                currentCoroutineContext().ensureActive()
                throw error
            } finally {
                finished = true
                onCancel.cancel()
                if (closeAfter) socket.close()
            }
        }
    }

    private companion object {
        const val CONNECT_TIMEOUT = 4_000
        const val PROBE_TIMEOUT = 5_000
        const val APPROVAL_TIMEOUT = 70_000
        const val MAX_HELLO = 64 * 1024
        const val MAX_AUTH = 64
    }
}
