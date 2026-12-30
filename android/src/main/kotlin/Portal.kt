package io.github.unayung.omaportal

import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.captionBar
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.LifecycleStartEffect
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/** How a stream is doing, for the bar above it. The title stays for the next one. */
class Status(title: MutableState<String>) {
    var note by mutableStateOf<String?>("Connecting…")
    var failed by mutableStateOf(false)
    var way by mutableStateOf("")
    var milliseconds by mutableStateOf<Float?>(null)

    /** What the window is called now. */
    var title by title

    /**
     * The keys that the bar holds and the shortcuts that close things there, once there is
     * something to press them for.
     */
    var holding by mutableStateOf(listOf<Pair<String, Int>>())
    var closing by mutableStateOf(listOf<Keys.Shortcut>())
    var press: (Keys.Shortcut) -> Unit = {}

    /** The modifiers that the bar holds for the next key. */
    var held by mutableIntStateOf(0)

    /** What an input method has begun to write. */
    var composing by mutableStateOf("")

    /** Whether a controller is paired. */
    var pad by mutableStateOf(false)

    /** Something that the user should know for a moment, and how often there was something. */
    var news by mutableStateOf<String?>(null)
    var told by mutableIntStateOf(0)
        private set

    fun tell(text: String) {
        news = text
        told++
    }
}

@Composable
fun Portal(store: Store, clipboard: Clipboard, target: Target, leave: () -> Unit) {
    var attempt by remember { mutableIntStateOf(0) }
    val title = remember { mutableStateOf(target.title) }
    BackHandler(onBack = leave)
    WithoutSystemBars()
    WithShortcuts()
    key(attempt, store.returns) {
        val context = LocalContext.current
        val status = remember { Status(title) }
        val picture = remember { Picture(context, target, store.json(target.machine), status, clipboard) }
        DisposableEffect(picture) {
            picture.leave = leave
            picture.again = { attempt++ }
            onDispose { picture.close() }
        }
        // Nobody sees it then, and a new one comes afterwards.
        LifecycleStartEffect(picture) { onStopOrDispose { picture.close() } }
        LaunchedEffect(status.told) {
            delay(5000)
            status.news = null
        }
        Shown(store, target, status, picture, leave) { attempt++ }
    }
}

@Composable
private fun WithoutSystemBars() {
    val window = LocalActivity.current!!.window
    val bars = remember(window) { WindowCompat.getInsetsController(window, window.decorView) }
    // They come back together with other apps, and with questions of the system.
    val front = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(front) {
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (front) bars.hide(WindowInsetsCompat.Type.systemBars())
    }
    DisposableEffect(bars) { onDispose { bars.show(WindowInsetsCompat.Type.systemBars()) } }
}

/** Those of a keyboard are for the computer whose picture is here, and not for Android. */
@Composable
private fun WithShortcuts() {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.BAKLAVA || Build.VERSION.SDK_INT_FULL < Build.VERSION_CODES_FULL.BAKLAVA_1) return
    val window = LocalActivity.current!!.window
    fun capture(on: Boolean) {
        window.attributes = window.attributes.apply { setKeyboardCaptureEnabled(on) }
    }
    DisposableEffect(window) {
        capture(true)
        onDispose { capture(false) }
    }
}

@Composable
private fun Shown(store: Store, target: Target, status: Status, picture: Picture, leave: () -> Unit, retry: () -> Unit) {
    var muted by remember { mutableStateOf(store.flag("muted")) }
    // Whether the picture has the bar's place. Then the bar is only shown for a moment.
    var full by remember { mutableStateOf(store.flag("full")) }
    var shown by remember { mutableStateOf(false) }
    // Whether a controller plays there. In another app, it would type.
    val playing = "plays ${target.machine.id} ${target.title}"
    var plays by remember { mutableStateOf(store.flag(playing)) }

    // What would cover some of it. The system's bars don't count: they only come for a moment,
    // or as a line at the bottom while there is a keyboard, and the picture keeps its size then.
    val covered = WindowInsets.displayCutout.union(WindowInsets.captionBar).union(WindowInsets.ime)
    BoxWithConstraints(Modifier.fillMaxSize().background(Color.Black).windowInsetsPadding(covered)) {
        val narrow = maxWidth < 600.dp
        val bar = @Composable {
            Bar(target, status, narrow, leave) {
                if (status.pad) {
                    Symbol(Icons.controller, if (plays) "Controller off" else "Controller on", if (plays) Style.accent else Color.White) {
                        plays = !plays
                        store.flag(playing, plays)
                    }
                }
                Symbol(if (muted) Icons.silence else Icons.sound, if (muted) "Sound on" else "Sound off") {
                    muted = !muted
                    store.flag("muted", muted)
                }
                Symbol(Icons.keyboard, "Keyboard") { picture.toggleKeyboard() }
                Symbol(if (full) Icons.smaller else Icons.larger, if (full) "Keep the bar" else "Hide the bar") {
                    full = !full
                    shown = false
                    store.flag("full", full)
                }
            }
        }
        Column {
            if (!full) bar()
            Box(Modifier.weight(1f).fillMaxWidth(), Alignment.Center) {
                AndroidView({ picture }, Modifier.fillMaxSize()) {
                    it.plays = status.pad && plays
                    it.muted = muted
                }
                status.note?.let { Note(it, status.failed, leave, retry) }
                if (status.composing.isNotEmpty()) {
                    Text(
                        status.composing, Modifier.align(Alignment.BottomCenter).padding(12.dp)
                            .background(Style.card, RoundedCornerShape(10.dp)).padding(horizontal = 14.dp, vertical = 8.dp),
                        fontSize = 18.sp,
                    )
                }
            }
        }
        if (full) {
            // Over the picture, whose size stays, so the window over there does, too.
            if (shown || status.news != null) Briefly(status.held, bar) { shown = false } else Handle { shown = true }
        }
    }
}

/** Goes away again if nobody touches it. */
@Composable
private fun Briefly(held: Int, bar: @Composable () -> Unit, hide: () -> Unit) {
    var stirred by remember { mutableIntStateOf(0) }
    Box(
        Modifier.pointerInput(Unit) {
            awaitPointerEventScope {
                while (true) {
                    awaitPointerEvent(PointerEventPass.Initial)
                    stirred++
                }
            }
        },
    ) { bar() }
    LaunchedEffect(stirred, held) {
        delay(4000)
        // What the bar holds still waits for its key.
        if (held == 0) hide()
    }
}

@Composable
private fun Handle(show: () -> Unit) {
    Box(Modifier.fillMaxWidth(), Alignment.TopCenter) {
        Box(Modifier.size(96.dp, 24.dp).clickable(onClickLabel = "Show the bar", onClick = show).semantics { contentDescription = "Show the bar" }, Alignment.Center) {
            Box(Modifier.size(44.dp, 5.dp).background(Color.White.copy(alpha = 0.4f), CircleShape).border(0.5.dp, Color.Black.copy(alpha = 0.4f), CircleShape))
        }
    }
}

@Composable
private fun Bar(target: Target, status: Status, narrow: Boolean, leave: () -> Unit, buttons: @Composable () -> Unit) {
    val keys = @Composable {
        // The keys that the keyboard on the screen lacks. These apply to the next one.
        for ((name, flag) in status.holding) {
            Key(name, if (status.held and flag != 0) Style.accent.copy(alpha = 0.35f) else Style.card) { status.held = status.held xor flag }
        }
        for (shortcut in status.closing) Key(shortcut.name) { status.press(shortcut) }
    }
    Column(Modifier.fillMaxWidth().background(Style.background)) {
        Row(Modifier.height(48.dp).padding(end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Symbol(Icons.back, "Close", onClick = leave)
            Row(Modifier.weight(1f), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                if (!narrow || status.news == null) {
                    Text(status.title, Modifier.weight(1f, fill = false), fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                if (!narrow) Text(target.machine.name, color = Style.faint, fontSize = 12.sp, maxLines = 1)
                status.news?.let { Text(it, color = Style.warning, fontSize = 12.sp, maxLines = if (narrow) 2 else 1, overflow = TextOverflow.Ellipsis) }
            }
            if (!narrow) {
                status.milliseconds?.let { Text("${status.way} · ${it.roundToInt()} ms", Modifier.padding(horizontal = 12.dp), Style.faint, fontSize = 12.sp, maxLines = 1) }
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) { keys() }
            }
            buttons()
        }
        // As high without any, so the picture keeps its size.
        if (narrow) Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 8.dp).height(34.dp), Arrangement.spacedBy(6.dp, Alignment.End)) { keys() }
    }
}

@Composable
private fun Symbol(icon: ImageVector, name: String, color: Color = Color.White, onClick: () -> Unit) {
    IconButton(onClick) { Icon(icon, name, tint = color) }
}

@Composable
private fun Key(name: String, color: Color = Style.card, onClick: () -> Unit) {
    Box(Modifier.height(34.dp).widthIn(min = 38.dp).clip(RoundedCornerShape(8.dp)).background(color).clickable(onClick = onClick).padding(horizontal = 9.dp), Alignment.Center) {
        // The signs of a Mac's keys are small in Android's fonts.
        Text(name, fontSize = if (name.length == 1) 19.sp else 14.sp, maxLines = 1)
    }
}

@Composable
private fun Note(text: String, failed: Boolean, leave: () -> Unit, retry: () -> Unit) {
    Column(
        Modifier.padding(16.dp).widthIn(max = 420.dp).background(Style.card, RoundedCornerShape(16.dp)).padding(24.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterHorizontally,
    ) {
        if (!failed) CircularProgressIndicator(Modifier.size(28.dp), strokeWidth = 3.dp)
        Text(text, textAlign = TextAlign.Center)
        if (failed) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedButton(leave) { Text("Close") }
                Button(retry) { Text("Try again") }
            }
        }
    }
}
