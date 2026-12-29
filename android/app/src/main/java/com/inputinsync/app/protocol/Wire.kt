package com.inputinsync.app.protocol

import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.json.JSONArray
import org.json.JSONObject

/**
 * The phone's side of the InputInSync wire protocol, kept in step with
 * `crates/inputinsync-protocol`. All numbers are little endian.
 */
object Modifiers {
    const val CTRL = 1
    const val SHIFT = 2
    const val ALT = 4
    const val META = 8
}

object MouseButtons {
    const val LEFT = 0
    const val RIGHT = 1
    const val MIDDLE = 2
}

/** A part of a screen as fractions of its width and height. */
data class Region(val x: Float, val y: Float, val w: Float, val h: Float) {
    companion object {
        val FULL = Region(0f, 0f, 1f, 1f)
    }
}

data class HostState(val name: String, val os: String, val remote: Boolean, val switchTo: String?)

data class RunningApp(
    val pid: Long,
    val name: String,
    val title: String,
    val isActive: Boolean,
    val isHidden: Boolean,
    val iconPngBase64: String?,
)

data class PairAck(
    val accepted: Boolean,
    val deviceName: String,
    val hostOs: String,
    val message: String,
    val secret: String?,
    val remote: Boolean,
)

/** What the computer sends. */
sealed interface Incoming {
    data class Ack(val ack: PairAck) : Incoming
    class AuthChallenge(val nonce: ByteArray) : Incoming
    class AuthResult(val accepted: Boolean, val mac: ByteArray) : Incoming
    data class Host(val state: HostState) : Incoming
    data class Apps(val apps: List<RunningApp>) : Incoming
    data class Pointer(val x: Float, val y: Float, val visible: Boolean) : Incoming

    /** A width of zero means the screen cannot be captured; no bytes means unchanged. */
    class Frame(val width: Int, val height: Int, val jpeg: ByteArray, val region: Region) : Incoming
    data class LinkResult(val opened: Boolean, val message: String) : Incoming
    data class Clipboard(val text: String) : Incoming
    data object HeartbeatAck : Incoming

    /** Where the computer can be reached, best first, as `host:port`. */
    data class Addresses(val addresses: List<String>) : Incoming
    data object Unknown : Incoming
}

object Wire {
    private const val UNIT = 65535f

    private fun frame(op: Int, size: Int, body: ByteBuffer.() -> Unit = {}): ByteArray {
        val buffer = ByteBuffer.allocate(size + 1).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(op.toByte())
        buffer.body()
        return buffer.array()
    }

    private fun Int.toWireShort(): Short = coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort()

    private fun Float.toUnit(): Short = (coerceIn(0f, 1f) * UNIT + 0.5f).toInt().toShort()

    private fun json(op: Int, value: JSONObject): ByteArray {
        val bytes = value.toString().toByteArray()
        return frame(op, 4 + bytes.size) { putInt(bytes.size).put(bytes) }
    }

    fun moveBy(dx: Int, dy: Int) = frame(0x01, 4) { putShort(dx.toWireShort()).putShort(dy.toWireShort()) }

    fun moveTo(x: Float, y: Float) = frame(0x02, 4) { putShort(x.toUnit()).putShort(y.toUnit()) }

    fun mouseButton(button: Int, down: Boolean) = frame(if (down) 0x03 else 0x04, 1) { put(button.toByte()) }

    fun wheel(dx: Int, dy: Int) = frame(0x05, 5) {
        putShort(dx.toWireShort()).putShort(dy.toWireShort()).put(1)
    }

    fun key(hidUsage: Int, modifiers: Int, down: Boolean) = frame(if (down) 0x06 else 0x07, 3) {
        putShort(hidUsage.toShort()).put(modifiers.toByte())
    }

    fun text(value: String): ByteArray {
        val bytes = value.toByteArray()
        require(bytes.size <= 0xFFFF) { "text is too long for one message" }
        return frame(0x08, 2 + bytes.size) { putShort(bytes.size.toShort()).put(bytes) }
    }

    fun heartbeat(timestamp: Long) = frame(0x12, 8) { putLong(timestamp) }

    fun clipboard(fetch: Boolean, value: String): ByteArray {
        val bytes = value.toByteArray()
        return frame(0x20, 5 + bytes.size) { put(if (fetch) 1 else 0).putInt(bytes.size).put(bytes) }
    }

    fun appsRequest() = frame(0x30, 0)

    fun activateApp(pid: Long) = frame(0x32, 12) { putInt(pid.toInt()).putLong(0) }

    /** [action] 1 hides or minimises, 2 ends the app. */
    fun appAction(pid: Long, action: Int) = frame(0x33, 5) { putInt(pid.toInt()).put(action.toByte()) }

    fun openLink(url: String) = json(
        0x34,
        JSONObject()
            .put("appKey", "default")
            .put("appName", "Browser")
            .put("url", url)
            .put("openNewWindow", false),
    )

    fun mirror(enabled: Boolean, maxWidth: Int, region: Region) = frame(0x41, 12) {
        put(if (enabled) 1 else 0).put(30).putShort(maxWidth.toShort())
        putShort(region.x.toUnit()).putShort(region.y.toUnit())
        putShort(region.w.toUnit()).putShort(region.h.toUnit())
    }

    fun switchDevice() = frame(0x43, 0)

    fun frameAck() = frame(0x47, 0)

    fun pairHello(deviceName: String, resolution: String, requestApproval: Boolean) = json(
        0x50,
        JSONObject()
            .put("deviceName", deviceName)
            .put("hostOs", "android")
            .put("resolution", resolution)
            .put("requestApproval", requestApproval)
            .put("shareOnly", false)
            .put("remote", true),
    )

    fun authHello() = frame(0x52, 0)

    fun authProof(nonce: ByteArray, mac: ByteArray) = frame(0x54, 64) { put(nonce).put(mac) }

    fun remoteSession() = frame(0x57, 0)

    /** Returns [Incoming.Unknown] for anything this build cannot read. */
    fun decode(data: ByteArray): Incoming = runCatching { read(data) }.getOrDefault(Incoming.Unknown)

    private fun read(data: ByteArray): Incoming {
        val buffer = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN)
        fun byte() = buffer.get().toInt() and 0xFF
        fun short() = buffer.short.toInt() and 0xFFFF
        fun unit() = short() / UNIT
        fun bytes(count: Int): ByteArray {
            require(count in 0..buffer.remaining())
            return ByteArray(count).also { buffer.get(it) }
        }
        fun jsonBody() = JSONObject(String(bytes(buffer.int)))

        return when (byte()) {
            0x14 -> Incoming.HeartbeatAck
            0x20 -> {
                byte()
                Incoming.Clipboard(String(bytes(buffer.int)))
            }
            0x31 -> {
                val list = jsonBody().getJSONArray("apps")
                Incoming.Apps(
                    List(list.length()) { index ->
                        val app = list.getJSONObject(index)
                        RunningApp(
                            pid = app.getLong("pid"),
                            name = app.getString("name"),
                            title = app.optString("title"),
                            isActive = app.optBoolean("isActive"),
                            isHidden = app.optBoolean("isHidden"),
                            iconPngBase64 = app.optionalString("iconPngBase64"),
                        )
                    },
                )
            }
            0x35 -> {
                val status = byte()
                Incoming.LinkResult(status == 0, String(bytes(short())))
            }
            0x40 -> {
                val width = short()
                val height = short()
                val jpeg = bytes(buffer.int)
                val region = if (buffer.remaining() >= 8) Region(unit(), unit(), unit(), unit()) else Region.FULL
                Incoming.Frame(width, height, jpeg, region)
            }
            0x42 -> jsonBody().let {
                Incoming.Host(
                    HostState(
                        name = it.getString("name"),
                        os = it.getString("os"),
                        remote = it.optBoolean("remote"),
                        switchTo = it.optionalString("switchTo"),
                    ),
                )
            }
            0x45 -> Incoming.Pointer(unit(), unit(), byte() != 0)
            0x58 -> {
                val list = JSONArray(String(bytes(buffer.int)))
                Incoming.Addresses(List(list.length()) { list.getString(it) })
            }
            0x51 -> jsonBody().let {
                Incoming.Ack(
                    PairAck(
                        accepted = it.getBoolean("accepted"),
                        deviceName = it.getString("deviceName"),
                        hostOs = it.getString("hostOs"),
                        message = it.optString("message"),
                        secret = it.optionalString("secret"),
                        remote = it.optBoolean("remote"),
                    ),
                )
            }
            0x53 -> Incoming.AuthChallenge(bytes(32))
            0x55 -> Incoming.AuthResult(byte() != 0, bytes(32))
            else -> Incoming.Unknown
        }
    }

    private fun JSONObject.optionalString(name: String): String? = if (isNull(name)) null else optString(name)
}
