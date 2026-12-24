package dev.glassdesk.app

import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.util.Base64
import android.util.Log
import androidx.credentials.CredentialManager
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.NoCredentialException
import java.security.MessageDigest

sealed interface Answer {
    /** WebAuthn's response, as JSON. */
    class Signed(val json: String) : Answer
    /** The person closed it. */
    data object Cancelled : Answer
    /** Not here (no passkey, nothing that keeps them, a build the site doesn't know): the website can still ask. */
    data object UseBrowser : Answer
}

/** Has Android ask for the passkey, over [activity]. [options] are WebAuthn's request options, as JSON. */
suspend fun askPasskey(activity: Activity, options: String): Answer = try {
    // Without a passkey here, Android's sheet would only offer another device's, and nothing to someone new.
    val request = GetCredentialRequest(listOf(GetPublicKeyCredentialOption(options)), preferImmediatelyAvailableCredentials = true)
    when (val c = CredentialManager.create(activity).getCredential(activity, request).credential) {
        is PublicKeyCredential -> Answer.Signed(c.authenticationResponseJson)
        else -> Answer.UseBrowser
    }
} catch (_: GetCredentialCancellationException) {
    Answer.Cancelled
} catch (_: NoCredentialException) {
    Answer.UseBrowser
} catch (e: GetCredentialException) {
    Log.i("glass", "passkey: ${e.type}: ${e.message}")
    Answer.UseBrowser
}

/** What a passkey's answer names as its origin when this app asked: the certificate it's signed with. */
@Suppress("DEPRECATION") // The newer call is Android 13's.
fun ownOrigin(context: Context): String {
    val info = context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
    val cert = info.signingInfo!!.apkContentsSigners.first().toByteArray()
    val hash = MessageDigest.getInstance("SHA-256").digest(cert)
    return "android:apk-key-hash:" + Base64.encodeToString(hash, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
}
