package io.github.unayung.omaportal

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import androidx.core.content.FileProvider
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

/**
 * The clipboard of this device, as one with those of the other computers: what was copied last
 * counts. Android tells the user when an app reads what another one has copied, so that only
 * happens when something is pasted.
 */
class Clipboard(private val context: Context) {
    private class Copy(val change: Long, val packet: ByteArray)

    private val board = context.getSystemService(ClipboardManager::class.java)
    private val main = Handler(Looper.getMainLooper())

    /** Up to this change, that computer has something newer than this device, or the same. */
    private var there: Pair<Long, String>? = null

    /** What was read last. */
    private var kept: Copy? = null

    private val latest get() = board.primaryClipDescription?.timestamp ?: 0

    /** Its number, as the protocol wants it. */
    val change get() = latest.toUInt()

    /** What a computer could paste from here, unless it has something newer. */
    fun offers(computer: String): Int? {
        val what = board.primaryClipDescription ?: return null
        return when {
            there == what.timestamp to computer -> null
            what.hasMimeType("image/*") -> IMAGE
            what.hasMimeType("text/*") -> TEXT
            else -> null
        }
    }

    /** What is in it now, on the main thread like this. */
    fun read(done: (ByteArray?) -> Unit) {
        val change = latest
        kept?.let { if (it.change == change) return done(it.packet) }
        val item = board.primaryClip?.getItemAt(0) ?: return done(null)
        // A picture takes a moment.
        thread {
            val packet = pack(item)?.takeIf { it.size in 2..MOST }
            main.post {
                if (packet != null) kept = Copy(change, packet)
                done(packet)
            }
        }
    }

    private fun pack(item: ClipData.Item): ByteArray? {
        val type = item.uri?.let(context.contentResolver::getType)
        if (type?.startsWith("image/") != true) return "T${item.coerceToText(context)}".encodeToByteArray()
        val packet = ByteArrayOutputStream().apply { write('I'.code) }
        try {
            if (type == PNG) {
                context.contentResolver.openInputStream(item.uri)?.use { it.copyTo(packet) }
            } else {
                val picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, item.uri)) { decoder, _, _ ->
                    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                }
                picture.compress(Bitmap.CompressFormat.PNG, 100, packet)
            }
        } catch (_: IOException) {
            return null
        } catch (_: SecurityException) {
            // The app that it came from doesn't share it anymore.
            return null
        }
        return packet.toByteArray()
    }

    /** Somebody copied this there. */
    fun take(packet: ByteArray, computer: String) {
        val content = packet.copyOfRange(1, packet.size)
        when (packet[0].toInt().toChar()) {
            'T' -> board.setPrimaryClip(ClipData.newPlainText("", content.decodeToString()))
            'P' -> {
                val clip = ClipData.newPlainText("", content.decodeToString())
                // The name of ClipDescription.EXTRA_IS_SENSITIVE, which came with Android 13.
                clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
                board.setPrimaryClip(clip)
                val own = latest
                main.postDelayed({ if (latest == own) board.clearPrimaryClip() }, BRIEF)
            }
            'I' -> board.setPrimaryClip(ClipData("", arrayOf(PNG), ClipData.Item(keep(content))))
            // Files stay there, and can be pasted there.
        }
        passed(computer)
    }

    /** Other apps get a picture out of a file. */
    private fun keep(picture: ByteArray): Uri {
        val folder = File(context.cacheDir, "clipboard")
        folder.deleteRecursively()
        folder.mkdirs()
        val file = File(folder, "${System.currentTimeMillis()}.png").apply { writeBytes(picture) }
        return FileProvider.getUriForFile(context, "${context.packageName}.clipboard", file)
    }

    /** That computer has something newer, even if it isn't coming. */
    fun passed(computer: String) {
        there = latest to computer
    }

    /** It has nothing anymore, not even what came from there. */
    fun emptied(computer: String) {
        if (there?.second == computer) there = null
    }

    companion object {
        const val TEXT = 1
        const val IMAGE = 2
        private const val PNG = "image/png"

        /** The most that fits through, and how long a password stays. */
        private const val MOST = 64 shl 20
        private const val BRIEF = 60_000L
    }
}
