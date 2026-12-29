package com.inputinsync.app.ui.remote

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.FilterChip
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.inputinsync.app.R
import com.inputinsync.app.protocol.Modifiers
import com.inputinsync.app.protocol.MouseButtons

/** The keys a phone keyboard lacks. Modifiers stay held until pressed again. */
@Composable
fun KeyRow(os: String, modifiers: Int, viewModel: RemoteViewModel) {
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        keysFor(os).forEach { key ->
            val size = Modifier.heightIn(min = 48.dp).widthIn(min = 56.dp)
                .semantics { contentDescription = key.description }
            if (key.modifier != 0) {
                FilterChip(
                    selected = modifiers and key.modifier != 0,
                    onClick = { viewModel.toggleModifier(key.modifier) },
                    label = { Text(key.label) },
                    modifier = size,
                )
            } else {
                FilledTonalButton({ viewModel.tapKey(key.hid) }, size) { Text(key.label) }
            }
        }
    }
}

/** Buttons for people who cannot or prefer not to use the gestures. */
@Composable
fun MouseRow(dragging: Boolean, viewModel: RemoteViewModel) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        val button = Modifier.weight(1f).heightIn(min = 48.dp)
        FilledTonalButton({ viewModel.click(MouseButtons.LEFT) }, button) { Text(stringResource(R.string.mouse_left)) }
        FilledTonalButton({ viewModel.click(MouseButtons.MIDDLE) }, button) { Text(stringResource(R.string.mouse_middle)) }
        FilledTonalButton({ viewModel.click(MouseButtons.RIGHT) }, button) { Text(stringResource(R.string.mouse_right)) }
        FilterChip(
            selected = dragging,
            onClick = { viewModel.drag(!dragging) },
            label = { Text(stringResource(R.string.mouse_hold)) },
            modifier = button,
        )
    }
}

/** Types on the computer as the phone's keyboard types here. */
@Composable
fun TypingBar(modifiers: Int, viewModel: RemoteViewModel) {
    var typed by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }

    OutlinedTextField(
        value = typed,
        onValueChange = { next ->
            val added = characters(next).lastOrNull()
            val shortcut = added?.takeIf {
                modifiers and (Modifiers.CTRL or Modifiers.ALT or Modifiers.META) != 0 &&
                    next == typed + it
            }?.let(::shortcutKey)
            if (shortcut != null) {
                viewModel.tapKey(shortcut)
                viewModel.releaseModifiers()
            } else {
                viewModel.type(typed, next)
                typed = next
            }
        },
        placeholder = { Text(stringResource(R.string.typing_hint)) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send, autoCorrectEnabled = false),
        keyboardActions = KeyboardActions(onSend = {
            viewModel.tapKey(Hid.RETURN)
            typed = ""
        }),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp).focusRequester(focus),
    )
}
