package dev.glassdesk.app

import android.app.Application
import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import java.io.File

class GlassApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        Native.init(this, File(filesDir, "glass").path, deviceName(), BuildConfig.BASE)
    }

    /** What the person calls it ("Ana's Pixel"), else its model. */
    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)?.trim()?.ifEmpty { null } ?: Build.MODEL
}

/** See the manifest: held by the browser tab a passkey is used in. */
class KeepAliveService : Service() {
    override fun onBind(intent: Intent): IBinder = Binder()
}
