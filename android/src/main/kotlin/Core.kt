package io.github.unayung.omaportal

import android.util.Log
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * The Rust half, see crates/omaportal-android. A machine is JSON, as in crates/omaportal-ipad.
 * What fails throws an IOException with the reason.
 */
object Core {
    init {
        System.loadLibrary("omaportal_android")
    }

    external fun newKey(): String

    external fun publicKey(key: String): String

    /** Connect anew next time, such as after the device slept. */
    external fun forget()

    /** Blocks until the answer is there. */
    external fun ask(machine: String, request: String): ByteArray

    /** Lives until `close`, which has to follow in any case. */
    external fun open(machine: String, request: String, listener: Listener): Long

    /** Every frame needs one, in order, or no more come. */
    external fun ack(session: Long, id: Long, decodeUs: Long)

    /** The geometry is that of the frame the user sees. See docs/transport.md for commands. */
    external fun send(session: Long, geometry: Long, command: String): Boolean

    /** Pastes this there, in the form of Event.CLIP. Later commands wait for it. */
    external fun paste(session: Long, geometry: Long, data: ByteArray): Boolean

    /** The answer to Event.WANTED, or nothing. */
    external fun give(session: Long, change: Int, data: ByteArray)

    external fun close(session: Long)
}

/** Hears of events on a thread of the stream, one at a time. */
fun interface Listener {
    fun hear(kind: Int, id: Long, geometry: Long, time: Long, data: ByteArray)
}

/** The numbers of include/omaportal.h, which says more about each. */
object Event {
    const val ENDED = 0
    const val CONNECTED = 1
    const val FORMAT = 2
    const val FRAME = 3
    const val CURSOR = 4
    const val AUDIO = 5
    const val ABLE = 6
    const val CLIP = 10
    const val PULSE = 11
    const val KEPT = 12
    const val WANTED = 13
    const val REFUSED = 14
    const val TITLE = 15
}

class Problem(val text: String) : Exception(text) {
    /** The fingerprint, if the user has to look at it first. */
    val unknown get() = rest("UNKNOWN_HOST ")
    val changed get() = rest("CHANGED_HOST ")
    val refused get() = text == "KEY_REFUSED"

    private fun rest(start: String) = if (text.startsWith(start)) text.removePrefix(start) else null
}

suspend fun ask(machine: String, request: String): String = withContext(Dispatchers.IO) {
    try {
        Core.ask(machine, request).decodeToString()
    } catch (e: IOException) {
        throw Problem(e.message.orEmpty())
    }
}

/** What a computer has open and could open. */
class Catalog(text: String) {
    class App(val name: String, val icon: String?, val running: Boolean)

    class Window(val id: Long, val pid: Long, val app: String, val title: String)

    private val abilities: Set<String>
    val apps: Map<String, App>
    val windows: List<Window>

    init {
        val said = JSONObject(text)
        abilities = said.optString("host").split(' ').toSet()
        val all = said.getJSONObject("apps")
        apps = all.keys().asSequence().associateWith { id ->
            all.getJSONObject(id).run { App(getString("name"), optString("icon").ifEmpty { null }, optBoolean("running")) }
        }
        val open = said.getJSONArray("windows")
        windows = List(open.length()) { i ->
            open.getJSONObject(i).run { Window(getLong("id"), getLong("pid"), getString("bundle"), getString("title")) }
        }
    }

    /** Whether the host knows this word. Older ones know fewer. */
    fun has(ability: String) = ability in abilities

    /** A Mac quits what runs, even without a window. The others close windows. */
    fun canQuit(app: String) = has("quit") && app != "com.apple.finder" &&
        (windows.any { it.app == app } || !has("linux") && apps[app]?.running == true)
}

/** One stream. All of this can be called from any thread, and does nothing after `close`. */
class Stream {
    private var raw = 0L
    private var closed = false

    @Synchronized
    fun open(machine: String, request: String, listener: Listener) {
        if (!closed) raw = Core.open(machine, request, listener)
    }

    @Synchronized
    fun ack(id: Long, decodeUs: Long) {
        if (raw != 0L) Core.ack(raw, id, decodeUs)
    }

    @Synchronized
    fun send(command: String, geometry: Long) {
        // Without what somebody has typed.
        if (raw != 0L && !Core.send(raw, geometry, command)) Log.e("Omaportal", "Refused: ${command.first()}")
    }

    @Synchronized
    fun paste(packet: ByteArray, geometry: Long) {
        if (raw != 0L) Core.paste(raw, geometry, packet)
    }

    @Synchronized
    fun give(change: Int, packet: ByteArray?) {
        if (raw != 0L) Core.give(raw, change, packet ?: ByteArray(0))
    }

    @Synchronized
    fun close() {
        closed = true
        if (raw != 0L) Core.close(raw)
        raw = 0
    }
}
