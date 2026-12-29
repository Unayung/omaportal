package io.github.unayung.omaportal

import android.Manifest
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Build
import androidx.test.uiautomator.By
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/** What this device plays, instead of a speaker's. */
class SoundTest : Rig() {
    private val rate = 48000

    @Test
    fun tone() {
        assumeTrue("Android 11 lets a test hear it", Build.VERSION.SDK_INT >= Build.VERSION_CODES.R)
        launch("0.4.7 offer files text tone")
        text("My game", 15).click()
        find(By.textStartsWith("⌘W"), 15)
        rig.uiAutomation.adoptShellPermissionIdentity(Manifest.permission.RECORD_AUDIO, "android.permission.CAPTURE_AUDIO_OUTPUT")
        val format = AudioFormat.Builder().setSampleRate(rate).setChannelMask(AudioFormat.CHANNEL_IN_STEREO).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build()
        val record = AudioRecord.Builder().setAudioSource(MediaRecorder.AudioSource.REMOTE_SUBMIX).setAudioFormat(format).setBufferSizeInBytes(4 * rate).build()
        try {
            record.startRecording()
            heard(record, 2)
            val sound = heard(record, 3)
            // Each of its waves has 120 samples and goes up through zero once.
            val rises = (1 until sound.size).filter { sound[it - 1] < 0 && sound[it] >= 0 }
            assertEquals(1200.0, rises.size.toDouble(), 2.0)
            val lengths = rises.zipWithNext { a, b -> b - a }.groupingBy { it }.eachCount()
            assertTrue("$lengths", lengths.keys.all { it in 119..121 })
            val tops = sound.asList().chunked(120).map { part -> part.maxOf { abs(it.toInt()) } }
            // As loud as this device is, all the time.
            assertTrue("${tops.min()} to ${tops.max()}", tops.min() > 0 && tops.max() - tops.min() <= 1 + tops.max() / 50)

            named("Sound off").click()
            heard(record, 1)
            assertEquals(0, heard(record, 1).maxOf { abs(it.toInt()) })
            named("Sound on").click()
            heard(record, 1)
            assertEquals(tops.max().toDouble(), heard(record, 1).maxOf { abs(it.toInt()) }.toDouble(), 1.0 + tops.max() / 50)
        } finally {
            record.release()
            Store(context).flag("muted", false)
        }
    }

    /** One side of what plays in the next seconds. */
    private fun heard(record: AudioRecord, seconds: Int): ShortArray {
        val both = ShortArray(2 * rate * seconds)
        var at = 0
        while (at < both.size) at += record.read(both, at, both.size - at).also { check(it > 0) { "$it" } }
        return ShortArray(rate * seconds) { both[2 * it] }
    }
}
