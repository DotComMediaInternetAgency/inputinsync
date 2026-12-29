package com.inputinsync.app

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import com.inputinsync.app.notification.RemoteNotification
import com.inputinsync.app.ui.InputInSyncRoot
import com.inputinsync.app.ui.ShareViewModel
import com.inputinsync.app.ui.theme.InputInSyncTheme

class MainActivity : ComponentActivity() {
    private val shared: ShareViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        // The app is always dark, so the system bar icons are always light.
        val bars = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) receive(intent)
        setContent {
            InputInSyncTheme {
                InputInSyncRoot(shared)
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        receive(intent)
    }

    /** A link shared from another app opens on the computer once connected. */
    private fun receive(intent: Intent?) {
        shared.open(intent?.getStringExtra(RemoteNotification.EXTRA_HOST))
        if (intent?.action == Intent.ACTION_SEND) {
            shared.offer(intent.getStringExtra(Intent.EXTRA_TEXT))
        }
    }
}
