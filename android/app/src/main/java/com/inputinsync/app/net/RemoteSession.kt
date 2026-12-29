package com.inputinsync.app.net

import com.inputinsync.app.protocol.Incoming
import com.inputinsync.app.protocol.Wire
import java.io.IOException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** An open session: messages queued with [send] go out in order. */
class RemoteSession(
    private val socket: FramedSocket,
    private val io: CoroutineDispatcher = Dispatchers.IO,
) {
    private val outgoing = Channel<ByteArray>(capacity = 512)

    /** Never blocks. Input is dropped rather than delayed when the link stalls. */
    fun send(message: ByteArray) {
        outgoing.trySend(message)
    }

    /** Runs until the connection ends; always throws. */
    suspend fun run(onMessage: suspend (Incoming) -> Unit): Nothing {
        try {
            coroutineScope {
                launch(io) {
                    for (message in outgoing) socket.write(message)
                }
                launch {
                    while (isActive) {
                        send(Wire.heartbeat(System.currentTimeMillis()))
                        delay(HEARTBEAT_MS)
                    }
                }
                launch(io) {
                    // The computer answers each heartbeat, so silence means it is gone.
                    socket.setReadTimeout(SILENCE_MS)
                    while (isActive) onMessage(Wire.decode(socket.read()))
                }
                launch {
                    try {
                        awaitCancellation()
                    } finally {
                        // Unblocks the reader.
                        socket.close()
                    }
                }
            }
            throw IOException("connection closed")
        } finally {
            socket.close()
            outgoing.close()
        }
    }

    private companion object {
        const val HEARTBEAT_MS = 2_000L
        const val SILENCE_MS = 8_000
    }
}
