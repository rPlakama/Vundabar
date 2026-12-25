package dev.vundabar.mobile

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import dagger.hilt.android.AndroidEntryPoint
import dev.vundabar.mobile.ui.shell.VundabarRoot

/**
 * Single-activity entry point. The adaptive Material 3 shell (bottom bar /
 * rail / permanent drawer + space switcher) and all feature routes live in
 * `ui/shell/AppShell.kt`; edge-to-edge is enabled so immersive reader and
 * player surfaces draw behind the system bars.
 */
@AndroidEntryPoint
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent {
            VundabarRoot()
        }
    }
}
