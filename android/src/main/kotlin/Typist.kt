package io.github.unayung.omaportal

import android.view.View
import android.view.inputmethod.BaseInputConnection

/**
 * Takes what a keyboard on the screen or an input method writes. They compose in here, and
 * only what they finish goes on.
 */
class Typist(
    view: View,
    /** What is being composed, for somebody to show it. */
    private val composes: (String) -> Unit,
    private val type: (String) -> Unit,
    private val tap: (code: Int) -> Unit,
    private val paste: () -> Unit,
) : BaseInputConnection(view, true) {
    private val text get() = editable!!

    /** The text stays empty but for that, so the computer there is the only one with a cursor. */
    private fun done(what: String): Boolean {
        text.clear()
        composes("")
        if (what.isNotEmpty()) type(what)
        return true
    }

    override fun commitText(what: CharSequence, cursor: Int) = done(what.toString())

    override fun setComposingText(what: CharSequence, cursor: Int): Boolean {
        super.setComposingText(what, cursor)
        composes(text.toString())
        return true
    }

    override fun finishComposingText() = done(text.toString())

    override fun closeConnection() {
        done(text.toString())
        super.closeConnection()
    }

    override fun deleteSurroundingText(before: Int, after: Int): Boolean {
        if (text.isNotEmpty()) return super.deleteSurroundingText(before, after)
        repeat(before) { tap(Keys.DELETE) }
        repeat(after) { tap(Keys.FORWARD_DELETE) }
        return true
    }

    override fun performEditorAction(action: Int): Boolean {
        tap(Keys.RETURN)
        return true
    }

    override fun performContextMenuAction(id: Int): Boolean {
        if (id == android.R.id.paste || id == android.R.id.pasteAsPlainText) paste()
        return true
    }
}
