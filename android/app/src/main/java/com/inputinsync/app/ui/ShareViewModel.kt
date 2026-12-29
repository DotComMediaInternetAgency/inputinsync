package com.inputinsync.app.ui

import androidx.lifecycle.ViewModel
import com.inputinsync.app.ui.remote.firstWebLink
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

/** What another app or the notification asked for. */
class ShareViewModel : ViewModel() {
    private val _link = MutableStateFlow<String?>(null)
    val link = _link.asStateFlow()

    private val _host = MutableStateFlow<String?>(null)
    val host = _host.asStateFlow()

    fun open(name: String?) {
        name?.let { _host.value = it }
    }

    fun opened() {
        _host.value = null
    }

    fun offer(text: String?) {
        firstWebLink(text)?.let { _link.value = it }
    }

    fun consume() {
        _link.value = null
    }
}
