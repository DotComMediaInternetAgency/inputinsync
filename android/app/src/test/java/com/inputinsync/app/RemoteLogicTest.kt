package com.inputinsync.app

import com.inputinsync.app.protocol.Region
import com.inputinsync.app.ui.remote.TypingEdit
import com.inputinsync.app.ui.remote.Zoom
import com.inputinsync.app.ui.remote.clamped
import com.inputinsync.app.ui.remote.firstWebLink
import com.inputinsync.app.ui.remote.fit
import com.inputinsync.app.ui.remote.keysFor
import com.inputinsync.app.ui.remote.regionInView
import com.inputinsync.app.ui.remote.screenPoint
import com.inputinsync.app.ui.remote.shortcutKey
import com.inputinsync.app.ui.remote.typingEdit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteLogicTest {
    @Test
    fun typingSendsOnlyTheDifference() {
        assertEquals(TypingEdit(0, listOf("o")), typingEdit("hell", "hello"))
        assertEquals(TypingEdit(2, listOf("he")), typingEdit("teh", "the"))
        assertEquals(TypingEdit(1, emptyList()), typingEdit("a😀", "a"))
        assertTrue(typingEdit("", "x".repeat(40)).pieces.all { it.length <= 16 })
    }

    @Test
    fun shortcutsAndKeys() {
        assertEquals(0x04, shortcutKey("A"))
        assertEquals(0x27, shortcutKey("0"))
        assertNull(shortcutKey("?"))
        assertEquals(0x45, keysFor("macos").last().hid)
        assertTrue(keysFor("windows").any { it.description == "Windows" })
    }

    @Test
    fun sharedTextGivesItsLink() {
        assertEquals("https://example.com/a?b=1", firstWebLink("Look https://example.com/a?b=1 now"))
        assertNull(firstWebLink("file:///etc/passwd"))
        assertNull(firstWebLink(null))
    }

    @Test
    fun zoomStaysInsideThePicture() {
        val picture = fit(1000f, 1000f, 2000, 1000)!!
        assertEquals(250f, picture.y)
        assertEquals(0f, Zoom(1f, 50f, 50f).clamped(picture).x)
        assertEquals(0.5f to 0.5f, screenPoint(picture, Zoom(), 500f, 500f))
        assertNull(screenPoint(picture, Zoom(), 500f, 100f))
        assertEquals(Region.FULL, regionInView(picture, Zoom(), Region.FULL))
        val part = regionInView(picture, Zoom(4f).clamped(picture), Region.FULL)
        assertTrue(part.w < 1f && part.h <= 1f)
    }
}
