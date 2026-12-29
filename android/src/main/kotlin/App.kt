package io.github.unayung.omaportal

import android.content.res.Resources
import android.graphics.Color.TRANSPARENT
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color

class App : ComponentActivity() {
    private lateinit var store: Store
    private var away = false

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(SystemBarStyle.dark(TRANSPARENT), SystemBarStyle.dark(TRANSPARENT))
        super.onCreate(savedInstanceState)
        volumeControlStream = AudioManager.STREAM_MUSIC
        // The shortcuts of a keyboard are for the computer whose picture is here.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA && Build.VERSION.SDK_INT_FULL >= Build.VERSION_CODES_FULL.BAKLAVA_1) {
            window.attributes = window.attributes.apply { setKeyboardCaptureEnabled(true) }
        }
        store = Store(applicationContext)
        val clipboard = Clipboard(applicationContext)
        setContent {
            MaterialTheme(Style.colors) {
                CompositionLocalProvider(LocalContentColor provides Style.colors.onBackground) {
                    Box(Modifier.fillMaxSize().background(Style.background)) {
                        var target by remember { mutableStateOf<Target?>(null) }
                        // The list is as it was after a look at something.
                        val kept = rememberSaveableStateHolder()
                        when (val open = target) {
                            null -> kept.SaveableStateProvider("list") { Launcher(store) { target = it } }
                            else -> Portal(store, clipboard, open) { target = null }
                        }
                    }
                }
            }
        }
    }

    // Android soon stops an app that nobody sees, and its connections with it.

    override fun onStop() {
        away = true
        super.onStop()
    }

    override fun onStart() {
        super.onStart()
        if (away) store.returned()
        away = false
    }
}

object Style {
    /** What people call this. */
    val device = if (Resources.getSystem().configuration.smallestScreenWidthDp >= 600) "tablet" else "phone"
    val accent = Color(0xFF7AA3F7)
    val background = Color(0xFF1C1C29)
    val card = Color(0xFF292B3B)
    val warning = Color(0xFFE0B069)
    val faint = Color(0xFFA0A3B8)
    val colors = darkColorScheme(
        primary = accent, onPrimary = Color(0xFF0E0E14), secondary = accent, secondaryContainer = card,
        background = background, surface = background, surfaceVariant = card, onSurfaceVariant = faint,
        surfaceContainerLow = card, surfaceContainer = card, surfaceContainerHigh = card, surfaceContainerHighest = card,
    )
}
