package com.inputinsync.app

import com.inputinsync.app.net.HostAddress
import com.inputinsync.app.protocol.Auth
import com.inputinsync.app.protocol.Incoming
import com.inputinsync.app.protocol.Region
import com.inputinsync.app.protocol.Wire
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private fun bytes(vararg values: Int) = ByteArray(values.size) { values[it].toByte() }

private fun hex(value: ByteArray) = value.joinToString("") { "%02x".format(it) }

class WireTest {
    @Test
    fun inputMatchesTheRustEncoding() {
        assertArrayEquals(bytes(0x01, 0xFB, 0xFF, 0x07, 0x00), Wire.moveBy(-5, 7))
        assertArrayEquals(bytes(0x02, 0xFF, 0xFF, 0x00, 0x00), Wire.moveTo(1f, 0f))
        assertArrayEquals(bytes(0x03, 0x01), Wire.mouseButton(1, true))
        assertArrayEquals(bytes(0x05, 0x01, 0x00, 0xFF, 0xFF, 0x01), Wire.wheel(1, -1))
        assertArrayEquals(bytes(0x06, 0x04, 0x00, 0x08), Wire.key(4, 8, true))
        assertArrayEquals(bytes(0x08, 0x02, 0x00, 'h'.code, 'i'.code), Wire.text("hi"))
        assertArrayEquals(bytes(0x33, 0x2A, 0, 0, 0, 0x02), Wire.appAction(42, 2))
        assertArrayEquals(
            bytes(0x41, 1, 30, 0x80, 0x07, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF),
            Wire.mirror(true, 1920, Region.FULL),
        )
        assertArrayEquals(bytes(0x57), Wire.remoteSession())
    }

    @Test
    fun pairingAsksToBeARemote() {
        val hello = Wire.pairHello("Phone", "1x1", true)
        val json = JSONObject(String(hello, 5, hello.size - 5))
        assertTrue(json.getBoolean("remote"))
        assertTrue(json.getBoolean("requestApproval"))
        assertEquals("android", json.getString("hostOs"))
    }

    @Test
    fun framesCarryTheirRegion() {
        val frame = Wire.decode(
            bytes(0x40, 0x80, 0x07, 0x38, 0x04, 2, 0, 0, 0, 9, 8, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF),
        ) as Incoming.Frame
        assertEquals(1920, frame.width)
        assertEquals(1080, frame.height)
        assertArrayEquals(bytes(9, 8), frame.jpeg)
        assertEquals(Region.FULL, frame.region)
    }

    @Test
    fun addressesAreRead() {
        val json = """["192.168.1.4:7445","mac.tail.ts.net:7445"]"""
        val message = bytes(0x58, json.length, 0, 0, 0) + json.toByteArray()
        assertEquals(
            Incoming.Addresses(listOf("192.168.1.4:7445", "mac.tail.ts.net:7445")),
            Wire.decode(message),
        )
    }

    @Test
    fun brokenAndUnknownMessagesAreIgnored() {
        assertEquals(Incoming.Unknown, Wire.decode(bytes()))
        assertEquals(Incoming.Unknown, Wire.decode(bytes(0x7E)))
        assertEquals(Incoming.Unknown, Wire.decode(bytes(0x31, 0xFF, 0xFF, 0xFF, 0x7F)))
    }

    /** Expected values from HMAC-SHA256 computed outside this app. */
    @Test
    fun handshakeMatchesTheComputer() {
        val server = ByteArray(32) { 1 }
        val client = ByteArray(32) { 2 }
        assertEquals("8d9022fd6a342d7ff0669549f9b096652c16a864b1b45df7777b187be5411870", hex(Auth.clientProof("secret", server, client)))
        assertTrue(!Auth.verifyServer("secret", server, client, ByteArray(32)))
    }

    @Test
    fun addresses() {
        assertEquals(HostAddress("192.168.1.2", 7445), HostAddress.parse(" 192.168.1.2 "))
        assertEquals(HostAddress("mac.local", 9000), HostAddress.parse("mac.local:9000"))
        assertEquals(HostAddress("fd7a::1", 7445), HostAddress.parse("fd7a::1"))
        assertEquals("[fd7a::1]:7445", HostAddress.parse("[fd7a::1]:7445").toString())
        assertNull(HostAddress.parse("host:99999"))
        assertNull(HostAddress.parse("http://host"))
    }
}
