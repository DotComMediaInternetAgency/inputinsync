package com.inputinsync.app.net

import java.io.Closeable
import java.io.DataInputStream
import java.io.IOException
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Length-prefixed frames over TCP. All calls block; use them off the main thread. */
class FramedSocket(private val socket: Socket = Socket()) : Closeable {
    private lateinit var input: DataInputStream
    private lateinit var output: OutputStream

    fun connect(address: HostAddress, timeoutMs: Int, readTimeoutMs: Int) {
        socket.tcpNoDelay = true
        socket.connect(InetSocketAddress(address.host, address.port), timeoutMs)
        socket.soTimeout = readTimeoutMs
        input = DataInputStream(socket.getInputStream().buffered())
        output = socket.getOutputStream()
    }

    fun setReadTimeout(timeoutMs: Int) {
        socket.soTimeout = timeoutMs
    }

    @Synchronized
    fun write(payload: ByteArray) {
        val frame = ByteBuffer.allocate(4 + payload.size).order(ByteOrder.LITTLE_ENDIAN)
        frame.putInt(payload.size).put(payload)
        output.write(frame.array())
        output.flush()
    }

    fun read(maxLength: Int = MAX_FRAME): ByteArray {
        val length = Integer.reverseBytes(input.readInt())
        if (length <= 0 || length > maxLength) throw IOException("invalid frame length")
        return ByteArray(length).also { input.readFully(it) }
    }

    override fun close() {
        runCatching { socket.close() }
    }

    companion object {
        const val MAX_FRAME = 16 * 1024 * 1024
    }
}
