package io.github.unayung.omaportal

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * A game controller that is paired with this device, for a game over there. A Mac lets nobody
 * pretend to be a controller, so the game gets keys that stand for its buttons: W, A, S and D
 * for the left stick, and J, K, U and I for the buttons at the right, bottom, top and left.
 */
class Pad(private val send: (key: Int, down: Boolean) -> Unit) {
    /** What is pressed on one of them, by Android's names, and where its sticks are. */
    data class State(
        val buttons: Set<Int> = setOf(),
        val x: Float = 0f,
        val y: Float = 0f,
        val hatX: Float = 0f,
        val hatY: Float = 0f,
        val left: Float = 0f,
        val right: Float = 0f,
    )

    var on = false
        set(value) {
            field = value
            update()
        }
    private val pads = mutableMapOf<Int, State>()
    private var down = setOf<Int>()

    /** Whether this came from a controller. */
    fun key(event: KeyEvent): Boolean {
        if (event.keyCode !in BUTTONS || !from(event)) return false
        val state = pads[event.deviceId] ?: State()
        val buttons = if (event.action == KeyEvent.ACTION_DOWN) state.buttons + event.keyCode else state.buttons - event.keyCode
        pads[event.deviceId] = state.copy(buttons = buttons)
        update()
        return true
    }

    fun moved(event: MotionEvent): Boolean {
        if (!event.isFromSource(InputDevice.SOURCE_JOYSTICK) || event.action != MotionEvent.ACTION_MOVE) return false
        fun axis(which: Int) = event.getAxisValue(which)
        pads[event.deviceId] = State(
            pads[event.deviceId]?.buttons.orEmpty(),
            axis(MotionEvent.AXIS_X), axis(MotionEvent.AXIS_Y), axis(MotionEvent.AXIS_HAT_X), axis(MotionEvent.AXIS_HAT_Y),
            // They have two names each.
            maxOf(axis(MotionEvent.AXIS_LTRIGGER), axis(MotionEvent.AXIS_BRAKE)),
            maxOf(axis(MotionEvent.AXIS_RTRIGGER), axis(MotionEvent.AXIS_GAS)),
        )
        update()
        return true
    }

    /** Nothing is heard of a button that is let go of in another app, or on one that went away. */
    fun leave() {
        pads.clear()
        update()
    }

    private fun update() {
        val keys = if (on) pads.values.flatMapTo(mutableSetOf()) { keys(it, down) } else setOf()
        val (gone, new) = (down - keys) to (keys - down)
        down = keys
        gone.sorted().forEach { send(it, false) }
        new.sorted().forEach { send(it, true) }
    }

    companion object {
        private const val W = 13
        private const val A = 0
        private const val S = 1
        private const val D = 2

        /** Android names the buttons at the right by their places, with A at the bottom. */
        private val BUTTONS = mapOf(
            KeyEvent.KEYCODE_BUTTON_A to 40, KeyEvent.KEYCODE_BUTTON_B to 38, KeyEvent.KEYCODE_BUTTON_X to 34, KeyEvent.KEYCODE_BUTTON_Y to 32,
            KeyEvent.KEYCODE_BUTTON_L1 to 12, KeyEvent.KEYCODE_BUTTON_R1 to 14, KeyEvent.KEYCODE_BUTTON_L2 to 6, KeyEvent.KEYCODE_BUTTON_R2 to 8,
            KeyEvent.KEYCODE_BUTTON_THUMBL to 3, KeyEvent.KEYCODE_BUTTON_THUMBR to 5,
            KeyEvent.KEYCODE_BUTTON_START to Keys.RETURN, KeyEvent.KEYCODE_BUTTON_SELECT to Keys.TAB,
            KeyEvent.KEYCODE_DPAD_LEFT to Keys.LEFT, KeyEvent.KEYCODE_DPAD_RIGHT to Keys.RIGHT,
            KeyEvent.KEYCODE_DPAD_DOWN to Keys.DOWN, KeyEvent.KEYCODE_DPAD_UP to Keys.UP,
        )

        private fun from(event: KeyEvent) = event.isFromSource(InputDevice.SOURCE_GAMEPAD) || event.isFromSource(InputDevice.SOURCE_JOYSTICK)

        /** Whether one is paired. Some phones have a sensor that only says so. */
        val here
            get() = InputDevice.getDeviceIds().any { id ->
                val device = InputDevice.getDevice(id)
                device != null && !device.isVirtual && device.supportsSource(InputDevice.SOURCE_GAMEPAD) &&
                    device.hasKeys(KeyEvent.KEYCODE_BUTTON_A).single()
            }

        /** The keys for what is pressed. `down` are those of a moment ago. */
        fun keys(state: State, down: Set<Int> = setOf()): Set<Int> {
            val keys = state.buttons.mapNotNullTo(mutableSetOf(), BUTTONS::get)
            if (state.left > 0.5) keys += 6
            if (state.right > 0.5) keys += 8
            if (state.hatX < -0.5) keys += Keys.LEFT
            if (state.hatX > 0.5) keys += Keys.RIGHT
            if (state.hatY < -0.5) keys += Keys.UP
            if (state.hatY > 0.5) keys += Keys.DOWN
            return keys + way(state.x, state.y, down)
        }

        /** One of eight directions. A stick near the edge of the middle doesn't flutter. */
        private fun way(x: Float, y: Float, down: Set<Int>): Set<Int> {
            val held = down.any { it == W || it == A || it == S || it == D }
            if (hypot(x, y) <= if (held) 0.3f else 0.4f) return setOf()
            // From the left over the top, since y grows downward.
            val eighth = (atan2(y, x) / (PI / 4)).roundToInt()
            return listOf(setOf(A), setOf(A, W), setOf(W), setOf(W, D), setOf(D), setOf(D, S), setOf(S), setOf(S, A), setOf(A))[eighth + 4]
        }
    }
}
