package io.github.unayung.omaportal

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONArray
import org.json.JSONObject

data class Machine(
    val id: String = UUID.randomUUID().toString(),
    val name: String = "",
    val host: String = "",
    val port: Int = 22,
    val user: String = "",
    /** The fingerprint that the user has agreed to. */
    val known: String? = null,
    val windows: Boolean = false,
) {
    /** For the Rust half, together with a key. */
    fun json() = JSONObject().put("host", host).put("port", port).put("user", user).put("known", known).put("windows", windows)

    companion object {
        fun of(saved: JSONObject) = saved.run {
            Machine(getString("id"), getString("name"), getString("host"), getInt("port"), getString("user"), optString("known").ifEmpty { null }, getBoolean("windows"))
        }
    }
}

/** The computers, and the key that lets this device in. */
class Store(context: Context) {
    private val saved = context.getSharedPreferences("omaportal", Context.MODE_PRIVATE)

    var machines by mutableStateOf(read())
        private set

    /** What each of them had last. */
    val catalogs = mutableStateMapOf<String, Catalog>()

    /** Goes up whenever the app comes back. */
    var returns by mutableIntStateOf(0)
        private set

    private val key by lazy {
        saved.getString("key", null)?.let(::open) ?: Core.newKey().also { new -> saved.edit { putString("key", seal(new)) } }
    }
    val publicKey by lazy { Core.publicKey(key) }

    private fun read(): List<Machine> {
        val all = JSONArray(saved.getString("machines", "[]"))
        return List(all.length()) { Machine.of(all.getJSONObject(it)) }
    }

    /** Adds one, or changes the one that it was. */
    fun put(machine: Machine) {
        val known = machines.any { it.id == machine.id }
        write(if (known) machines.map { if (it.id == machine.id) machine else it } else machines + machine)
    }

    fun remove(machine: Machine) = write(machines.filter { it.id != machine.id })

    private fun write(new: List<Machine>) {
        machines = new
        saved.edit { putString("machines", JSONArray(new.map { it.json().put("id", it.id).put("name", it.name) }).toString()) }
    }

    /** One of them the way the Rust half wants it. */
    fun json(machine: Machine) = machine.json().put("key", key).toString()

    fun flag(name: String) = saved.getBoolean(name, false)

    fun flag(name: String, on: Boolean) = saved.edit { putBoolean(name, on) }

    fun returned() {
        Core.forget()
        returns++
    }

    // The key stays on this device, and only as something that its own chip can read.

    private fun chip(): SecretKey {
        val chip = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (chip.getKey("ssh-key", null) as? SecretKey)?.let { return it }
        val use = KeyGenParameterSpec.Builder("ssh-key", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply { init(use) }.generateKey()
    }

    private fun seal(text: String): String {
        val cipher = Cipher.getInstance(CIPHER).apply { init(Cipher.ENCRYPT_MODE, chip()) }
        return Base64.encodeToString(cipher.iv + cipher.doFinal(text.encodeToByteArray()), Base64.NO_WRAP)
    }

    /** Nothing if the chip has another one now, such as after its user was removed. */
    private fun open(sealed: String): String? = try {
        val all = Base64.decode(sealed, Base64.NO_WRAP)
        val cipher = Cipher.getInstance(CIPHER).apply { init(Cipher.DECRYPT_MODE, chip(), GCMParameterSpec(128, all, 0, 12)) }
        cipher.doFinal(all, 12, all.size - 12).decodeToString()
    } catch (_: GeneralSecurityException) {
        null
    }

    private companion object {
        const val CIPHER = "AES/GCM/NoPadding"
    }
}
