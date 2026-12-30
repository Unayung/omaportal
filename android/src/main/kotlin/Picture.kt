package io.github.unayung.omaportal

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Rect
import android.graphics.RectF
import android.hardware.input.InputManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.HapticFeedbackConstants
import android.view.InputDevice
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PointerIcon
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import kotlin.math.hypot
import kotlin.math.min
import kotlin.math.roundToInt

/** What to open. The words are those of a request to the host. */
data class Target(
    val machine: Machine,
    val request: String,
    val title: String,
    /** Whether it takes the size that it has here. The screen of somebody else doesn't. */
    val follows: Boolean = true,
)

/** The picture, and everything that fingers, a pointer and keys do to it. */
@SuppressLint("ViewConstructor")
class Picture(
    context: Context, private val target: Target,
    /** As the Rust half wants it. */
    private val machine: String,
    private val status: Status, private val clipboard: Clipboard,
) : ViewGroup(context), SurfaceHolder.Callback, Hands, InputManager.InputDeviceListener {

    /** Ends this, but not what is open there. */
    var leave: () -> Unit = {}

    /** Wants another one of these in its place. */
    var again: () -> Unit = {}

    /** Whether a controller's buttons go there. Nobody touches the screen or types then. */
    var plays = false
        set(value) {
            if (value && !field) keyboard(false)
            field = value
            pad.on = value
            keepScreenOn = value
        }

    /** Then the host doesn't even send any. */
    var muted = false
        set(value) {
            val new = field != value
            field = value
            if (new && size != null) mute()
        }

    private val main = Handler(Looper.getMainLooper())
    private val density = resources.displayMetrics.density
    private val computer = target.machine.id

    /** Everything there, and not just an app. */
    private val whole = target.request.startsWith("main") || target.request.startsWith("virtual")
    private val stream = Stream()
    private val decoder = Decoder(Watcher())
    private val sound = Sound()
    private val pad = Pad { key, down -> send("K $key ${if (down) 1 else 0} 0 0") }
    private val fingers = Fingers(this)
    private val hold = Runnable { fingers.hold() }
    private var opened = false
    private var closed = false

    /** Those of the picture that is on the screen, and where that is in points. */
    private var size: Pair<Int, Int>? = null
    private var geometry = 0L
    private val area = RectF()
    private var allowed = false

    /** The last size that the host was asked for. */
    private var asked = ""
    private val fit = Runnable {
        val command = pixels(width, height, density)?.let { "S ${it.width} ${it.height} ${it.scale}" }
        if (command != null && command != asked) {
            asked = command
            send(command)
        }
    }

    /** What the host can do. */
    private var able = setOf<String>()

    /** The last change there that it told of, and the one here that it may ask for. */
    private var heard = 0u
    private var offered: UInt? = null

    /** Commands that wait until a paste has been read. */
    private var queue: MutableList<Pair<String, Long>>? = null

    init {
        isFocusable = true
        isFocusableInTouchMode = true
        defaultFocusHighlightEnabled = false
        val screen = SurfaceView(context)
        screen.holder.addCallback(this)
        addView(screen)
        status.press = { shortcut ->
            Keys.press(shortcut.code, shortcut.flags).forEach(::send)
            letGo()
        }
    }

    // The stream

    private fun open() = stream.open(machine, target.request) { kind, id, geometry, time, data ->
        when (kind) {
            Event.FORMAT -> decoder.learn(data)
            Event.FRAME -> decoder.decode(id, geometry, data)
            Event.AUDIO -> sound.play(data)
            else -> main.post { if (!closed) hear(kind, time, data) }
        }
    }

    private fun hear(kind: Int, time: Long, data: ByteArray) {
        when (kind) {
            Event.CONNECTED -> {
                val (_, _, may, way) = data.decodeToString().split(' ')
                allowed = may == "1"
                status.way = if (way == "quic") "QUIC" else "SSH"
                if (!allowed) status.note = "This computer doesn't let others control it."
            }
            Event.ABLE -> able = data.decodeToString().split(' ').toSet()
            Event.CURSOR -> shape(data)
            Event.PULSE -> status.milliseconds = time / 1000f
            Event.TITLE -> data.decodeToString().let { if (!whole && it.isNotEmpty()) status.title = it }
            Event.CLIP -> {
                clipboard.take(data, computer)
                heard = maxOf(heard, time.toUInt())
            }
            Event.KEPT -> {
                // As KEPT_NOTHING and KEPT_TOO_LARGE say.
                val why = data[0].toInt()
                if (why == 3) clipboard.emptied(computer) else clipboard.passed(computer)
                if (why == 1) status.tell("Copied over there only, as it is larger than 64 MB")
                heard = maxOf(heard, time.toUInt())
            }
            Event.WANTED -> give(time.toUInt())
            Event.REFUSED -> status.tell("It couldn't be pasted there")
            Event.ENDED -> end(data.decodeToString().ifEmpty { "It was closed there." })
        }
    }

    private fun end(why: String) {
        status.failed = true
        status.holding = listOf()
        status.closing = listOf()
        status.milliseconds = null
        status.note = why
    }

    private inner class Watcher : Decoder.Hears {
        override fun shown(geometry: Long, width: Int, height: Int) {
            main.post { if (!closed) this@Picture.shown(geometry, width to height) }
        }

        override fun done(id: Long, us: Long) = stream.ack(id, us)

        override fun failed(why: String) {
            main.post { if (!closed) end(why) }
        }
    }

    private fun shown(geometry: Long, new: Pair<Int, Int>) {
        this.geometry = geometry
        if (size == new) return
        val first = size == null
        size = new
        requestLayout()
        if (!first) return
        status.note = null
        if (allowed) {
            status.holding = Keys.holding(able)
            status.closing = Keys.closing(able)
        }
        // Its window comes to the front there.
        send("F")
        if (muted) mute()
        ask()
    }

    fun close() {
        if (closed) return
        closed = true
        plays = false
        main.removeCallbacksAndMessages(null)
        removeCallbacks(hold)
        removeCallbacks(fit)
        stream.close()
        decoder.end()
        sound.end()
    }

    private fun mute() = send("U ${if (muted) 1 else 0}")

    private fun send(command: String) {
        queue?.add(command to geometry) ?: stream.send(command, geometry)
    }

    // Its place

    override fun surfaceCreated(holder: SurfaceHolder) {
        decoder.show(holder.surface)
        // Each picture needs all before it, so none may come before there is a place for it.
        if (opened) again() else open()
        opened = true
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {}

    override fun surfaceDestroyed(holder: SurfaceHolder) = decoder.show(null)

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val (w, h) = size ?: (width to height)
        val part = min(width / w.toFloat(), height / h.toFloat())
        val (x, y) = (width - w * part) / 2 to (height - h * part) / 2
        area.set(x / density, y / density, (width - x) / density, (height - y) / density)
        getChildAt(0).layout(x.roundToInt(), y.roundToInt(), (width - x).roundToInt(), (height - y).roundToInt())
        // Fingers at the edge belong to the picture, which has a way back above it.
        systemGestureExclusionRects = listOf(Rect(0, 0, width, height))
        if (changed) ask()
    }

    /**
     * Asks for a picture as large as this view, once that stays the same for a moment. It has
     * as many pixels for a point, so text is as large as in other apps here.
     */
    private fun ask() {
        removeCallbacks(fit)
        if (target.follows && allowed && size != null) postDelayed(fit, 200)
    }

    /** 0…65535 in the picture, or nothing outside of it. */
    private fun place(x: Float, y: Float, clamped: Boolean): Pair<Int, Int>? {
        if (size == null || !clamped && !area.contains(x, y)) return null
        fun part(v: Float) = (v.coerceIn(0f, 1f) * 65535).roundToInt()
        return part((x - area.left) / area.width()) to part((y - area.top) / area.height())
    }

    private fun move(x: Float, y: Float, clamped: Boolean = false, flags: Int = 0): Boolean {
        val (across, down) = place(x, y, clamped) ?: return false
        send("M $across $down 0 $flags")
        return true
    }

    // The clipboard

    /** Before something that may paste. The content only leaves when an app asks for it. */
    private fun offer() {
        if (!allowed || "offer" !in able) return
        val kind = clipboard.offers(computer) ?: return
        val change = clipboard.change
        offered = change
        send("O $kind $change $heard")
    }

    /** Once for each offer, and only what was offered. */
    private fun give(change: UInt) {
        if (offered != change || clipboard.change != change) return stream.give(change.toInt(), null)
        offered = null
        clipboard.read { stream.give(change.toInt(), it) }
    }

    private fun paste() {
        if (!allowed) return
        if (clipboard.offers(computer) == null || whole && "linux" in able) {
            // Such a desktop has its own idea of Super+V.
            offer()
            return Keys.press(Keys.V, Keys.COMMAND).forEach(::send)
        }
        if (queue != null) return
        // What is held would get in the way of the key that pastes.
        send("R 0 0 0 0")
        val geometry = geometry
        queue = mutableListOf()
        clipboard.read { packet ->
            if (packet != null) stream.paste(packet, geometry) else status.tell("There was nothing to paste")
            val later = queue.orEmpty()
            queue = null
            later.forEach { (command, geometry) -> stream.send(command, geometry) }
        }
    }

    // Fingers

    private class Click(val button: Int, val x: Float, val y: Float, val time: Long)

    private var clicks = 0
    private var last: Click? = null

    /** Counts quick clicks in the same place, as double and triple clicks. */
    private fun count(button: Int, x: Float, y: Float): Int {
        val new = Click(button, x, y, SystemClock.uptimeMillis())
        val again = last?.let { it.button == button && new.time - it.time < 400 && hypot(x - it.x, y - it.y) < 24 } == true
        clicks = if (again) clicks + 1 else 1
        last = new
        return clicks
    }

    /** Where a click could lead to a menu that pastes. */
    private fun opensMenus(button: Int, flags: Int) = button != 0 || flags and Keys.CONTROL != 0 || whole || "linux" in able

    private val held get() = status.held

    private fun letGo() {
        status.held = 0
    }

    override fun click(button: Int, x: Float, y: Float) {
        if (!move(x, y, flags = held)) return
        if (opensMenus(button, held)) offer()
        val n = count(button, x, y)
        send("B $button 1 $n $held")
        send("B $button 0 $n $held")
        letGo()
    }

    override fun held() {
        performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
    }

    override fun grab(x: Float, y: Float) {
        if (move(x, y)) send("B 0 1 1 0")
    }

    override fun drag(x: Float, y: Float) {
        move(x, y, clamped = true)
    }

    override fun drop(x: Float, y: Float) {
        move(x, y, clamped = true)
        send("B 0 0 1 0")
    }

    override fun scroll(phase: Int, up: Int, left: Int, x: Float, y: Float) {
        if (phase == 1) move(x, y)
        send("W $up $left $phase 0")
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(e: MotionEvent): Boolean {
        // At once, and not where it might be in the next picture.
        if (e.actionMasked == MotionEvent.ACTION_DOWN) requestUnbufferedDispatch(e)
        if (e.isFromSource(InputDevice.SOURCE_MOUSE)) return pointed(e)
        fun places(without: Int = -1) = (0 until e.pointerCount).filter { it != without }.map { e.getX(it) / density to e.getY(it) / density }
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                fingers.down(e.eventTime, places())
                postDelayed(hold, Fingers.HOLD)
            }
            MotionEvent.ACTION_POINTER_DOWN -> fingers.down(e.eventTime, places())
            MotionEvent.ACTION_MOVE -> fingers.move(e.eventTime, places())
            MotionEvent.ACTION_POINTER_UP -> fingers.up(places(e.actionIndex))
            MotionEvent.ACTION_UP -> {
                removeCallbacks(hold)
                fingers.end(e.eventTime)
            }
            MotionEvent.ACTION_CANCEL -> {
                removeCallbacks(hold)
                fingers.cancel(e.eventTime)
            }
        }
        return true
    }

    // A mouse or touchpad

    /** The button of a pointer that is down. */
    private var button: Int? = null

    /** Two fingers on a touchpad, which Android turns into one that drags without a button. */
    private var slide: Pair<Float, Float>? = null
    private val scroll = Scroll(this)
    private var wheel = 0f to 0f

    private fun pointed(e: MotionEvent): Boolean {
        val (x, y) = e.x / density to e.y / density
        val flags = Keys.flags(e.metaState)
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> if (e.buttonState == 0) {
                slide = x to y
                scroll.begin(x, y)
            } else if (button == null && move(x, y, flags = flags)) {
                val pressed = when (e.buttonState) {
                    MotionEvent.BUTTON_SECONDARY -> 1
                    MotionEvent.BUTTON_TERTIARY -> 2
                    else -> 0
                }
                button = pressed
                if (opensMenus(pressed, flags)) offer()
                send("B $pressed 1 ${count(pressed, x, y)} $flags")
            }
            MotionEvent.ACTION_MOVE -> slide?.let { (lastX, lastY) ->
                slide = x to y
                scroll.move(e.eventTime, x - lastX, y - lastY)
            } ?: button?.let { move(x, y, clamped = true, flags) }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                if (slide != null) scroll.end(e.eventTime)
                slide = null
                button?.let {
                    move(x, y, clamped = true)
                    send("B $it 0 $clicks $flags")
                }
                button = null
            }
        }
        return true
    }

    override fun onHoverEvent(e: MotionEvent): Boolean {
        if (e.actionMasked != MotionEvent.ACTION_HOVER_EXIT) move(e.x / density, e.y / density, flags = Keys.flags(e.metaState))
        return true
    }

    override fun onGenericMotionEvent(e: MotionEvent): Boolean {
        if (pad.moved(e)) return true
        if (e.actionMasked != MotionEvent.ACTION_SCROLL) return super.onGenericMotionEvent(e)
        val left = wheel.first - e.getAxisValue(MotionEvent.AXIS_HSCROLL) * STEP
        val up = wheel.second + e.getAxisValue(MotionEvent.AXIS_VSCROLL) * STEP
        wheel = left - left.toInt() to up - up.toInt()
        if (up.toInt() != 0 || left.toInt() != 0) send("W ${up.toInt()} ${left.toInt()} 0 ${Keys.flags(e.metaState)}")
        return true
    }

    /** The pointer of that computer: its size, its tip, and its colors at twice the size. */
    private fun shape(data: ByteArray) {
        if (data.size <= 12) return
        fun number(at: Int) = (data[at].toInt() and 255 shl 8) or (data[at + 1].toInt() and 255)
        val (width, height) = number(4) to number(6)
        if (width == 0 || height == 0 || data.size != 12 + 16 * width * height) return
        val colors = IntArray(4 * width * height) { i ->
            val (r, g, b, a) = List(4) { data[12 + 4 * i + it].toInt() and 255 }
            (a shl 24) or (r shl 16) or (g shl 8) or b
        }
        val picture = Bitmap.createBitmap(colors, 2 * width, 2 * height, Bitmap.Config.ARGB_8888)
        val (w, h) = (width * density).roundToInt() to (height * density).roundToInt()
        fun tip(at: Int, end: Int) = (number(at) * density).coerceIn(0f, end - 1f)
        pointerIcon = PointerIcon.create(Bitmap.createScaledBitmap(picture, w, h, true), tip(8, w), tip(10, h))
    }

    // Keys

    /** The ones that are down, by their numbers here. */
    private val down = mutableMapOf<Int, Keys.Key>()

    /** The ones that somebody holds, which can be up again before an input method has passed them on. */
    private val pressed = mutableSetOf<Int>()

    /** One that waits for its letter. */
    private var accent = 0

    /** The ones that no input method has seen. */
    private val early = mutableSetOf<Int>()

    /**
     * An input method doesn't know what the bar holds, and would compose with the letter. All
     * others go through it, so that they stay in order.
     */
    override fun onKeyPreIme(code: Int, e: KeyEvent) = when (e.action) {
        KeyEvent.ACTION_DOWN -> {
            pressed += code
            (code in early || held != 0 && status.composing.isEmpty()) && onKeyDown(code, e).also { if (it) early += code }
        }
        KeyEvent.ACTION_UP -> {
            // Super and its like stay down until those with them have been passed on, see onKeyUp.
            if (code !in Keys.modifiers) pressed -= code
            early.remove(code) && onKeyUp(code, e)
        }
        else -> false
    }

    private fun press(code: Int, key: Keys.Key, e: KeyEvent) {
        // What repeats is only known there if its first one was, too.
        val again = down.put(code, key) != null && e.repeatCount > 0
        stroke(key.code, true, again, key.flags)
        if (code !in pressed) release(code, e)
    }

    private fun release(code: Int, e: KeyEvent): Boolean {
        val key = down.remove(code) ?: return false
        // What types something keeps its Shift.
        val typed = code !in Keys.special && code !in Keys.modifiers
        stroke(key.code, false, false, if (typed) key.flags else Keys.flags(e.metaState))
        return true
    }

    override fun onKeyDown(code: Int, e: KeyEvent): Boolean {
        if (pad.key(e)) return true
        val flags = Keys.flags(e.metaState)
        val shortcut = (flags or held) and (Keys.CONTROL or Keys.OPTION or Keys.COMMAND) != 0
        if (shortcut || code in Keys.special || code in Keys.modifiers) {
            val key = Keys.code(code, e.keyCharacterMap[code, 0].toChar()) ?: return super.onKeyDown(code, e)
            press(code, Keys.Key(key, flags), e)
            return true
        }
        val typed = e.unicodeChar
        if (typed == 0) return super.onKeyDown(code, e)
        if (typed and KeyCharacterMap.COMBINING_ACCENT != 0) {
            accent = typed and KeyCharacterMap.COMBINING_ACCENT_MASK
            return true
        }
        val both = if (accent != 0) KeyEvent.getDeadChar(accent, typed) else 0
        accent = 0
        val text = String(Character.toChars(if (both != 0) both else typed))
        val key = text.singleOrNull()?.let(Keys::key)
        if (key != null) press(code, key, e) else type(text)
        return true
    }

    override fun onKeyUp(code: Int, e: KeyEvent): Boolean {
        pressed -= code
        return pad.key(e) || release(code, e) || super.onKeyUp(code, e)
    }

    /** What may paste together with V. */
    private val pastes get() = Keys.COMMAND or if ("linux" in able) Keys.CONTROL else 0

    /**
     * As the other viewers do it, see docs/shortcuts.md: an app stays open with Command+Q, and
     * a Mac doesn't hide or leave the only window that is here.
     */
    private fun keeps(code: Int, flags: Int, down: Boolean): Boolean {
        if (whole || flags and Keys.SHIFT.inv() != Keys.COMMAND) return false
        if (code == Keys.Q && flags == Keys.COMMAND) {
            if (down) leave()
            return true
        }
        return "linux" !in able && "windows" !in able && code in listOf(Keys.H, Keys.M, Keys.GRAVE, Keys.TAB, Keys.SPACE)
    }

    private fun stroke(code: Int, down: Boolean, again: Boolean, flags: Int) {
        val all = flags or held
        if (keeps(code, all, down)) {
            // Not for the other computer.
        } else if (code == Keys.V && all == Keys.COMMAND) {
            if (down && !again) paste()
        } else {
            if (down && !again && code == Keys.V && all and pastes != 0) offer()
            send("K $code ${if (down) 1 else 0} ${if (again) 1 else 0} $all")
        }
        if (!down && code !in Keys.modifiers.values) letGo()
    }

    private fun tap(code: Int) {
        stroke(code, down = true, again = false, 0)
        stroke(code, down = false, again = false, 0)
    }

    private fun type(text: String) {
        val key = if (held != 0) text.firstOrNull()?.lowercaseChar()?.let(Keys::key) else null
        if (key != null) tap(key.code) else Keys.typing(text).forEach(::send)
    }

    /** The keyboard on the screen comes if somebody asks for it, since it covers the picture. */
    fun toggleKeyboard() = keyboard(ViewCompat.getRootWindowInsets(this)?.isVisible(WindowInsetsCompat.Type.ime()) != true)

    private fun keyboard(on: Boolean) {
        val keyboards = context.getSystemService(InputMethodManager::class.java)
        if (on) {
            requestFocus()
            keyboards.showSoftInput(this, 0)
        } else {
            keyboards.hideSoftInputFromWindow(windowToken, 0)
        }
    }

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(info: EditorInfo): InputConnection {
        info.inputType = EditorInfo.TYPE_CLASS_TEXT or EditorInfo.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        // The picture stays, and nobody learns what is typed there.
        info.imeOptions = EditorInfo.IME_ACTION_NONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI or
            EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        return Typist(this, { status.composing = it }, ::type, ::tap, ::paste)
    }

    // Coming and going

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        requestFocus()
        // The one of the search would stay and cover the picture, and later this one the list.
        keyboard(false)
        context.getSystemService(InputManager::class.java).registerInputDeviceListener(this, main)
        status.pad = Pad.here
    }

    override fun onDetachedFromWindow() {
        context.getSystemService(InputManager::class.java).unregisterInputDeviceListener(this)
        keyboard(false)
        super.onDetachedFromWindow()
    }

    override fun onInputDeviceAdded(id: Int) {
        status.pad = Pad.here
    }

    override fun onInputDeviceChanged(id: Int) = onInputDeviceAdded(id)

    override fun onInputDeviceRemoved(id: Int) {
        pad.leave()
        status.pad = Pad.here
    }

    /** Nothing is heard of keys that are let go of in another app. */
    override fun onWindowFocusChanged(focused: Boolean) {
        super.onWindowFocusChanged(focused)
        if (focused) return
        pad.leave()
        if (down.isNotEmpty()) send("R 0 0 0 0")
        down.clear()
    }

    class Pixels(val width: Int, val height: Int, val scale: Int)

    companion object {
        /** Points for a step of the wheel, as in the viewer for computers. */
        private const val STEP = 36

        /** Within what the protocol allows, as Size::fit does it. */
        fun pixels(width: Int, height: Int, density: Float): Pixels? {
            if (width <= 0 || height <= 0) return null
            val factor = min(maxOf(1f, 640f / width, 400f / height), 4096f / maxOf(width, height))
            fun even(v: Int) = (v * factor).roundToInt() and 1.inv()
            if (even(width) < 640 || even(height) < 400) return null
            return Pixels(even(width), even(height), (120 * density * factor).roundToInt())
        }
    }
}
