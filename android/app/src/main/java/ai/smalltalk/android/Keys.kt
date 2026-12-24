package ai.smalltalk.android

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * API keys, encrypted with a key that never leaves the phone's keystore. Each one is tied to its place in the
 * settings: moved to another, it can no longer be read.
 */
object Keys {
    private const val ALIAS = "api-keys"
    private const val STORE = "AndroidKeyStore"
    private const val IV = 12
    private var known: HashMap<String, String>? = null

    private fun file(context: Context) = context.applicationContext.getSharedPreferences("keys", Context.MODE_PRIVATE)

    private fun secret(create: Boolean): SecretKey {
        val store = KeyStore.getInstance(STORE).apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        check(create) { "no keystore key" }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).run {
            init(KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT).setKeySize(256)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
            generateKey()
        }
    }

    private fun cipher() = Cipher.getInstance("AES/GCM/NoPadding")

    /** Reads all keys once. The keystore takes a moment, so [warm] does this before the first dictation. */
    private fun all(context: Context) = known ?: HashMap<String, String>().also { all ->
        for ((slot, value) in file(context).all) runCatching {
            val bytes = Base64.decode(value as String, Base64.NO_WRAP)
            val cipher = cipher()
            cipher.init(Cipher.DECRYPT_MODE, secret(create = false), GCMParameterSpec(128, bytes, 0, IV))
            cipher.updateAAD(slot.toByteArray())
            all[slot] = cipher.doFinal(bytes, IV, bytes.size - IV).decodeToString()
        }.onFailure {
            // Another phone's file, or a lost keystore key. The user is asked for the key again.
            Log.add(context, "A saved API key could not be read: ${it.javaClass.simpleName}")
        }
        known = all
    }

    @Synchronized
    fun warm(context: Context) {
        all(context)
    }

    @Synchronized
    fun get(context: Context, slot: String) = all(context)[slot]

    @Synchronized
    fun remove(context: Context, slot: String) {
        all(context).remove(slot)
        file(context).edit().remove(slot).apply()
    }

    @Synchronized
    fun put(context: Context, slot: String, key: String) {
        val all = all(context)
        fun encrypt(): String {
            val cipher = cipher()
            // The keystore makes a new IV each time and refuses one from the app.
            cipher.init(Cipher.ENCRYPT_MODE, secret(create = true))
            cipher.updateAAD(slot.toByteArray())
            return Base64.encodeToString(cipher.iv + cipher.doFinal(key.toByteArray()), Base64.NO_WRAP)
        }
        val coded = try {
            encrypt()
        } catch (error: java.security.GeneralSecurityException) {
            // The keystore key is broken. Only when nothing depends on it, it can be made again.
            if (all.isNotEmpty()) throw error
            KeyStore.getInstance(STORE).apply { load(null) }.deleteEntry(ALIAS)
            encrypt()
        }
        file(context).edit().putString(slot, coded).apply()
        all[slot] = key
    }
}
