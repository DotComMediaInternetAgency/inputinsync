package com.inputinsync.app.ui.remote

import com.inputinsync.app.protocol.Region
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min

/** Where the whole remote screen sits, unzoomed, inside the viewer. */
data class Picture(val x: Float, val y: Float, val width: Float, val height: Float, val viewWidth: Float, val viewHeight: Float)

/** Zoom and pan: a picture point `p` shows at `offset + p * scale`. */
data class Zoom(val scale: Float = 1f, val x: Float = 0f, val y: Float = 0f) {
    companion object {
        const val MAX = 5f
    }
}

fun fit(viewWidth: Float, viewHeight: Float, screenWidth: Int, screenHeight: Int): Picture? {
    if (viewWidth <= 0 || viewHeight <= 0 || screenWidth <= 0 || screenHeight <= 0) return null
    val k = min(viewWidth / screenWidth, viewHeight / screenHeight)
    val width = screenWidth * k
    val height = screenHeight * k
    return Picture((viewWidth - width) / 2, (viewHeight - height) / 2, width, height, viewWidth, viewHeight)
}

/** The zoom at which the screen covers the whole view, centred. */
fun fillZoom(picture: Picture): Zoom {
    val scale = max(picture.viewWidth / picture.width, picture.viewHeight / picture.height).coerceIn(1f, Zoom.MAX)
    return Zoom(scale, picture.viewWidth / 2 * (1 - scale), picture.viewHeight / 2 * (1 - scale)).clamped(picture)
}

/** Keeps the zoomed picture covering the view, or centred where it is smaller. */
fun Zoom.clamped(picture: Picture): Zoom {
    val s = scale.coerceIn(1f, Zoom.MAX)
    fun along(offset: Float, start: Float, size: Float, room: Float) =
        if (s * size <= room) {
            (room - s * size) / 2 - s * start
        } else {
            min(-s * start, max(room - s * (start + size), offset))
        }
    return Zoom(
        s,
        along(x, picture.x, picture.width, picture.viewWidth),
        along(y, picture.y, picture.height, picture.viewHeight),
    )
}

/** Zooms by [factor] around the point the fingers are on. */
fun Zoom.pinched(picture: Picture, centerX: Float, centerY: Float, panX: Float, panY: Float, factor: Float): Zoom {
    val next = (scale * factor).coerceIn(1f, Zoom.MAX)
    val ratio = next / scale
    return Zoom(
        next,
        centerX + panX - (centerX - x) * ratio,
        centerY + panY - (centerY - y) * ratio,
    ).clamped(picture)
}

/** The place on the remote screen under a point of the view, or `null` outside it. */
fun screenPoint(picture: Picture, zoom: Zoom, viewX: Float, viewY: Float): Pair<Float, Float>? {
    val x = ((viewX - zoom.x) / zoom.scale - picture.x) / picture.width
    val y = ((viewY - zoom.y) / zoom.scale - picture.y) / picture.height
    return if (x in 0f..1f && y in 0f..1f) x to y else null
}

/** Pans so that the remote pointer stays away from the edges of the view. */
fun Zoom.following(picture: Picture, pointerX: Float, pointerY: Float): Zoom {
    if (scale <= 1f) return this
    fun keep(offset: Float, at: Float, room: Float): Float {
        val margin = room * 0.2f
        val shown = offset + at * scale
        return offset + min(room - margin, max(margin, shown)) - shown
    }
    return Zoom(
        scale,
        keep(x, picture.x + pointerX * picture.width, picture.viewWidth),
        keep(y, picture.y + pointerY * picture.height, picture.viewHeight),
    ).clamped(picture)
}

/**
 * The part of the remote screen to ask for: what is in view with a margin, or
 * [current] while it still covers the view closely enough.
 */
fun regionInView(picture: Picture, zoom: Zoom, current: Region): Region {
    if (zoom.scale <= 1.05f) return Region.FULL
    fun clip(from: Float, size: Float): Pair<Float, Float> {
        val a = max(0f, from)
        val b = min(1f, from + size)
        return a to max(0f, b - a)
    }
    val (x, w) = clip((-zoom.x / zoom.scale - picture.x) / picture.width, picture.viewWidth / zoom.scale / picture.width)
    val (y, h) = clip((-zoom.y / zoom.scale - picture.y) / picture.height, picture.viewHeight / zoom.scale / picture.height)
    val slack = 0.001f
    val covered = x >= current.x - slack && y >= current.y - slack &&
        x + w <= current.x + current.w + slack && y + h <= current.y + current.h + slack
    if (covered && current.w <= w * 2 && current.h <= h * 2) return current
    val (nx, nw) = clip(x - w * 0.25f, w * 1.5f)
    val (ny, nh) = clip(y - h * 0.25f, h * 1.5f)
    return Region(nx, ny, nw, nh)
}

/** As many pixels as the view can show for that part of the screen. */
fun wantedWidth(picture: Picture?, zoom: Zoom, region: Region, dataSaver: Boolean): Int {
    val cap = when {
        dataSaver -> 640
        zoom.scale > 1.3f -> 1920
        else -> 1280
    }
    if (picture == null) return min(cap, 960)
    val pixels = region.w * picture.width * zoom.scale
    return min(cap, max(320, ceil(pixels / 160).toInt() * 160))
}
