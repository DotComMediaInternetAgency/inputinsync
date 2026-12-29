package com.inputinsync.app

import android.app.Application
import com.inputinsync.app.data.HostStore
import com.inputinsync.app.data.KeyCipher
import com.inputinsync.app.net.Discovery
import com.inputinsync.app.net.HostClient

/** Holds the objects that live as long as the process (manual dependency injection). */
class AppContainer(application: Application) {
    val store = HostStore(application, KeyCipher())
    val client = HostClient()
    val discovery = Discovery(application)
}

class InputInSyncApplication : Application() {
    val container by lazy { AppContainer(this) }
}
