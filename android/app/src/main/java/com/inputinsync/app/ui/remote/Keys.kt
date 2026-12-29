package com.inputinsync.app.ui.remote

import com.inputinsync.app.protocol.Modifiers
import java.text.BreakIterator

/** A key of the key row: either a modifier that stays held, or a key press. */
data class Key(val label: String, val description: String, val hid: Int = 0, val modifier: Int = 0)

object Hid {
    const val RETURN = 0x28
    const val BACKSPACE = 0x2A
}

/** Keys as printed on the keyboard of the computer being driven. */
fun keysFor(os: String): List<Key> {
    val windows = os == "windows"
    return buildList {
        add(Key("esc", "Escape", hid = 0x29))
        add(Key("⇥", "Tab", hid = 0x2B))
        add(Key("⇧", "Shift", modifier = Modifiers.SHIFT))
        add(Key(if (windows) "Ctrl" else "⌃", "Control", modifier = Modifiers.CTRL))
        if (windows) {
            add(Key("Win", "Windows", modifier = Modifiers.META))
            add(Key("Alt", "Alt", modifier = Modifiers.ALT))
        } else {
            add(Key("⌥", "Option", modifier = Modifiers.ALT))
            add(Key("⌘", "Command", modifier = Modifiers.META))
        }
        add(Key("⌫", "Backspace", hid = Hid.BACKSPACE))
        add(Key("⏎", "Return", hid = Hid.RETURN))
        add(Key("←", "Left arrow", hid = 0x50))
        add(Key("↓", "Down arrow", hid = 0x51))
        add(Key("↑", "Up arrow", hid = 0x52))
        add(Key("→", "Right arrow", hid = 0x4F))
        add(Key("space", "Space", hid = 0x2C))
        add(Key("⌦", "Forward delete", hid = 0x4C))
        add(Key("home", "Home", hid = 0x4A))
        add(Key("end", "End", hid = 0x4D))
        add(Key("pg↑", "Page up", hid = 0x4B))
        add(Key("pg↓", "Page down", hid = 0x4E))
        (1..12).forEach { add(Key("F$it", "F$it", hid = 0x39 + it)) }
    }
}

/** The key behind a typed letter or digit, for shortcuts. */
fun shortcutKey(character: String): Int? {
    val c = character.singleOrNull()?.lowercaseChar() ?: return null
    return when (c) {
        in 'a'..'z' -> 0x04 + (c - 'a')
        in '1'..'9' -> 0x1E + (c - '1')
        '0' -> 0x27
        else -> null
    }
}

/** Whole characters as Backspace sees them, so an emoji counts once. */
fun characters(text: String): List<String> {
    val breaks = BreakIterator.getCharacterInstance().apply { setText(text) }
    return buildList {
        var start = breaks.first()
        var end = breaks.next()
        while (end != BreakIterator.DONE) {
            add(text.substring(start, end))
            start = end
            end = breaks.next()
        }
    }
}

/** What turns [before] on the computer into [after]. */
data class TypingEdit(val backspaces: Int, val pieces: List<String>)

fun typingEdit(before: String, after: String): TypingEdit {
    val old = characters(before)
    val new = characters(after)
    var same = 0
    while (same < old.size && same < new.size && old[same] == new[same]) same++
    // macOS drops the end of a long text event, so pastes go in pieces.
    val pieces = mutableListOf<String>()
    val piece = StringBuilder()
    for (character in new.drop(same)) {
        if (piece.isNotEmpty() && piece.length + character.length > 16) {
            pieces += piece.toString()
            piece.clear()
        }
        piece.append(character)
    }
    if (piece.isNotEmpty()) pieces += piece.toString()
    return TypingEdit(old.size - same, pieces)
}

private val WEB_LINK = Regex("""https?://[^\s<>"]+""", RegexOption.IGNORE_CASE)

/** The first web address in shared text. */
fun firstWebLink(text: String?): String? = text?.let { WEB_LINK.find(it)?.value }
