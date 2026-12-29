package com.inputinsync.app.ui.remote

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.positionChanged
import com.inputinsync.app.protocol.MouseButtons

/** The same speed as the web remote: 1.6 units for each density-independent pixel. */
private const val SPEED = 1.6f

interface TrackpadActions {
    fun move(dx: Float, dy: Float)
    fun scroll(dx: Float, dy: Float)
    fun click(button: Int)
    fun drag(down: Boolean)
}

/**
 * One finger moves and taps to click; two scroll and tap to right-click; three
 * tap to middle-click; a long press then moving drags.
 */
fun Modifier.trackpad(actions: TrackpadActions, onDragStarted: () -> Unit): Modifier =
    pointerInput(actions) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false)
            var fingers = 1
            var travelled = Offset.Zero
            var moved = false
            var dragging = false
            var ended = false
            val scale = SPEED / density
            try {
                while (!ended) {
                    // Waiting without movement is how a long press shows itself.
                    val event = if (!moved && !dragging && fingers == 1) {
                        withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) { awaitPointerEvent() }
                    } else {
                        awaitPointerEvent()
                    }
                    if (event == null) {
                        dragging = true
                        onDragStarted()
                        actions.drag(true)
                        continue
                    }
                    fingers = maxOf(fingers, event.changes.count { it.pressed })
                    val active = event.changes.filter { it.pressed && it.positionChanged() }
                    if (active.isNotEmpty()) {
                        val delta = active.fold(Offset.Zero) { sum, change -> sum + change.positionChange() } / active.size.toFloat()
                        travelled += delta
                        if (travelled.getDistance() > viewConfiguration.touchSlop) moved = true
                        if (moved || dragging) {
                            if (fingers >= 2) {
                                actions.scroll(delta.x * scale, delta.y * scale)
                            } else {
                                actions.move(delta.x * scale, delta.y * scale)
                            }
                        }
                        active.forEach { it.consume() }
                    }
                    ended = event.changes.none { it.pressed }
                }
                if (!moved && !dragging) {
                    actions.click(
                        when (fingers) {
                            1 -> MouseButtons.LEFT
                            2 -> MouseButtons.RIGHT
                            else -> MouseButtons.MIDDLE
                        },
                    )
                }
            } finally {
                if (dragging) actions.drag(false)
            }
        }
    }
