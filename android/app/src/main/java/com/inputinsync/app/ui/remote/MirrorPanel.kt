package com.inputinsync.app.ui.remote

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.input.pointer.PointerId
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.inputinsync.app.R
import com.inputinsync.app.protocol.MouseButtons
import com.inputinsync.app.protocol.Region
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * The live screen, with pinch to zoom and either trackpad or direct touch. The
 * zoom is owned by the caller, whose menu can reset it.
 */
@Composable
fun MirrorPanel(
    viewModel: RemoteViewModel,
    hostName: String,
    hostOs: String,
    zoom: Zoom,
    onZoom: (Zoom) -> Unit,
    modifier: Modifier = Modifier,
) {
    val mirror by viewModel.mirror.collectAsStateWithLifecycle()
    val settings by viewModel.view.collectAsStateWithLifecycle()
    var size by remember { mutableStateOf(IntSize.Zero) }
    var region by remember(hostName) { mutableStateOf(Region.FULL) }
    // A view dragged away stays put until the pointer moves again.
    var followPaused by remember { mutableStateOf(false) }
    val latestZoom by rememberUpdatedState(zoom)
    val latestOnZoom by rememberUpdatedState(onZoom)
    val shot = mirror.picture
    val picture = shot?.let { fit(size.width.toFloat(), size.height.toFloat(), it.screenWidth, it.screenHeight) }
    val latestPicture by rememberUpdatedState(picture)
    val latestDirect by rememberUpdatedState(settings.directTouch)

    LaunchedEffect(mirror.pointer) {
        followPaused = false
        val pointer = mirror.pointer
        val current = latestPicture
        if (settings.follow && pointer != null && pointer.visible && current != null) {
            latestOnZoom(latestZoom.following(current, pointer.x, pointer.y))
        }
    }

    // Filling the screen follows the space available, such as after rotating.
    var filled by remember { mutableStateOf(false) }
    LaunchedEffect(settings.fill, picture) {
        if (picture == null) return@LaunchedEffect
        if (settings.fill) {
            val pointer = mirror.pointer
            val next = fillZoom(picture)
            latestOnZoom(if (settings.follow && pointer != null) next.following(picture, pointer.x, pointer.y) else next)
        } else if (filled) {
            latestOnZoom(Zoom())
        }
        filled = settings.fill
    }

    // Asks for other pixels only once the view has settled.
    LaunchedEffect(zoom, picture, settings.dataSaver) {
        delay(60)
        region = if (picture == null) Region.FULL else regionInView(picture, zoom, region)
        viewModel.mirror(true, wantedWidth(picture, zoom, region, settings.dataSaver), region)
    }
    DisposableEffect(viewModel) {
        onDispose { viewModel.mirror(false) }
    }

    Column(modifier) {
        val description = stringResource(R.string.screen_of, hostName)
        Box(
            Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.surfaceContainerLowest)
                .clipToBounds()
                .onSizeChanged { size = it }
                .semantics { contentDescription = description }
                .pointerInput(viewModel) {
                    awaitEachGesture {
                        val first = awaitFirstDown()
                        var fingers = 1
                        var moved = false
                        var travelled = 0f
                        var last = first.position
                        // Fingers that touch and lift without moving are a tap;
                        // once they move they pinch.
                        var touching = 0
                        var pinching = false
                        val starts = mutableMapOf<PointerId, Offset>()
                        fun tapWithMore() {
                            if (touching >= 2 && !pinching) {
                                val button = if (touching == 2) MouseButtons.RIGHT else MouseButtons.MIDDLE
                                if (latestDirect) {
                                    latestPicture?.let { screenPoint(it, latestZoom, last.x, last.y) }
                                        ?.let { viewModel.clickAt(it.first, it.second, button) }
                                } else {
                                    viewModel.click(button)
                                }
                            }
                            touching = 0
                            pinching = false
                            starts.clear()
                        }
                        while (true) {
                            val event = awaitPointerEvent()
                            val pressed = event.changes.filter { it.pressed }
                            if (pressed.isEmpty()) break
                            fingers = maxOf(fingers, pressed.size)
                            // The held finger may stay down and tap again.
                            if (pressed.size < 2) tapWithMore()
                            val current = latestPicture ?: continue
                            if (pressed.size >= 2) {
                                touching = maxOf(touching, pressed.size)
                                pressed.forEach { starts.getOrPut(it.id) { it.position } }
                                pinching = pinching || pressed.any {
                                    (it.position - starts.getValue(it.id)).getDistance() > viewConfiguration.touchSlop
                                }
                                // Direct touch clicks where the first finger is.
                                pressed.firstOrNull { it.id == first.id }?.let { last = it.position }
                                if (!pinching) {
                                    event.changes.forEach { it.consume() }
                                    continue
                                }
                                val center = event.calculateCentroid()
                                val pan = event.calculatePan()
                                latestOnZoom(latestZoom.pinched(current, center.x - pan.x, center.y - pan.y, pan.x, pan.y, event.calculateZoom()))
                                followPaused = true
                            } else if (fingers == 1) {
                                // A finger left over from a pinch moves nothing.
                                val change = pressed.first()
                                val delta = change.positionChange()
                                travelled += delta.getDistance()
                                if (travelled > viewConfiguration.touchSlop) moved = true
                                if (moved) {
                                    if (latestDirect) {
                                        latestOnZoom(latestZoom.copy(x = latestZoom.x + delta.x, y = latestZoom.y + delta.y).clamped(current))
                                        followPaused = true
                                    } else {
                                        viewModel.moveBy(delta.x * 1.6f / density, delta.y * 1.6f / density)
                                    }
                                }
                                last = change.position
                            }
                            event.changes.forEach { it.consume() }
                        }
                        // Both lifted at once.
                        tapWithMore()
                        if (fingers == 1 && !moved) {
                            if (latestDirect) {
                                latestPicture?.let { screenPoint(it, latestZoom, last.x, last.y) }
                                    ?.let { viewModel.clickAt(it.first, it.second) }
                            } else {
                                viewModel.click(0)
                            }
                        }
                    }
                },
            contentAlignment = Alignment.Center,
        ) {
            if (shot != null && picture != null) {
                Canvas(Modifier.fillMaxSize()) {
                    fun draw(part: ScreenImage) {
                        val left = zoom.x + (picture.x + part.region.x * picture.width) * zoom.scale
                        val top = zoom.y + (picture.y + part.region.y * picture.height) * zoom.scale
                        drawImage(
                            part.image,
                            dstOffset = IntOffset(left.roundToInt(), top.roundToInt()),
                            dstSize = IntSize(
                                (part.region.w * picture.width * zoom.scale).roundToInt(),
                                (part.region.h * picture.height * zoom.scale).roundToInt(),
                            ),
                        )
                    }
                    mirror.backdrop
                        ?.takeIf { shot.region != Region.FULL && it.screenWidth == shot.screenWidth }
                        ?.let(::draw)
                    draw(shot)
                    val pointer = mirror.pointer
                    if (pointer != null && pointer.visible) {
                        // Drawn at a fixed size, whatever the zoom.
                        val x = zoom.x + (picture.x + pointer.x * picture.width) * zoom.scale
                        val y = zoom.y + (picture.y + pointer.y * picture.height) * zoom.scale
                        translate(x, y) {
                            val unit = 1.3.dp.toPx()
                            val arrow = Path().apply {
                                moveTo(0f, 0f)
                                lineTo(0f, 14 * unit)
                                lineTo(3.5f * unit, 11 * unit)
                                lineTo(5.8f * unit, 16 * unit)
                                lineTo(8.2f * unit, 14.9f * unit)
                                lineTo(5.9f * unit, 10 * unit)
                                lineTo(10 * unit, 10 * unit)
                                close()
                            }
                            drawPath(arrow, Color.White)
                            drawPath(arrow, Color.Black, style = Stroke(unit))
                        }
                    }
                }
            } else {
                val message = when {
                    !mirror.unavailable -> stringResource(R.string.screen_starting)
                    hostOs == "macos" -> stringResource(R.string.screen_unavailable_mac, hostName)
                    else -> stringResource(R.string.screen_unavailable, hostName)
                }
                Text(message, Modifier.padding(24.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}
