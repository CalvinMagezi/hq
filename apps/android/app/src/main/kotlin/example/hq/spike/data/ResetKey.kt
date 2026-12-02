package example.hq.spike.data

import android.app.KeyguardManager
import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.UserNotAuthenticatedException
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Base64

/**
 * The key that resets a forgotten app-lock PIN on this phone (`crates/hq-web/src/app_lock_reset.rs`). A phone that runs
 * HQ itself has no shell for `hq lock clear`, so when the PIN is set the app makes a P-256 key in the Android Keystore
 * that signs only within [AUTH_SECS] of the phone's own screen lock being passed, and HQ keeps its public half. Someone
 * holding the phone without its screen lock cannot sign, and the private half never leaves the Keystore.
 */
object ResetKey {
    private const val ALIAS = "hq_lock_reset"
    private const val STORE = "AndroidKeyStore"
    private const val AUTH_SECS = 30
    private const val PREFIX = "hq-lock-reset:"

    sealed interface Signed {
        data class Ok(val signature: String) : Signed
        /** The screen lock was not passed in the last few seconds: ask for it, then sign again. */
        data object NeedsScreenLock : Signed
        /** The key is gone or no longer usable (the screen lock was removed or changed); no reset from this phone. */
        data object Gone : Signed
    }

    /** What the phone signs: the prefix and the challenge, exactly as HQ checks it. */
    fun message(challenge: String): ByteArray = (PREFIX + challenge).toByteArray(Charsets.UTF_8)

    /** Whether the phone has a screen lock (PIN, pattern, password); without one there is nothing to guard the key. */
    fun phoneIsSecure(ctx: Context): Boolean = ctx.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true

    /** Makes a new key, replacing any old one, and returns its public half as base64 DER; null with no screen lock. */
    fun make(ctx: Context): String? {
        if (!phoneIsSecure(ctx)) return null
        return runCatching {
            val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setUserAuthenticationRequired(true)
                .apply {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        setUserAuthenticationParameters(AUTH_SECS, KeyProperties.AUTH_DEVICE_CREDENTIAL or KeyProperties.AUTH_BIOMETRIC_STRONG)
                    } else {
                        @Suppress("DEPRECATION")
                        setUserAuthenticationValidityDurationSeconds(AUTH_SECS)
                    }
                }
                .build()
            val gen = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, STORE)
            gen.initialize(spec)
            Base64.getEncoder().encodeToString(gen.generateKeyPair().public.encoded)
        }.getOrNull()
    }

    private fun store(): KeyStore = KeyStore.getInstance(STORE).apply { load(null) }

    fun exists(): Boolean = runCatching { store().containsAlias(ALIAS) }.getOrDefault(false)

    /** Signs [challenge] for HQ. */
    fun sign(challenge: String): Signed = try {
        when (val key = store().getKey(ALIAS, null)) {
            is PrivateKey -> {
                val s = Signature.getInstance("SHA256withECDSA")
                s.initSign(key)
                s.update(message(challenge))
                Signed.Ok(Base64.getEncoder().encodeToString(s.sign()))
            }
            else -> Signed.Gone
        }
    } catch (e: UserNotAuthenticatedException) {
        Signed.NeedsScreenLock
    } catch (e: KeyPermanentlyInvalidatedException) {
        Signed.Gone
    } catch (e: java.security.GeneralSecurityException) {
        Signed.Gone
    }
}
