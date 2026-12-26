package ai.smalltalk.android

import android.app.Application

class SmallTalkApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        Log.crashes(this)
        val main = getProcessName() == packageName
        // The speech workers are processes of their own and need none of this. The subtitles read the settings.
        if (!main && !getProcessName().endsWith(":subtitles")) return
        Native.attach(filesDir.path, applicationInfo.nativeLibraryDir, Log.file(this).path, SettingsHost(this))
        if (main) Prefs(this).run { dropTrailingSpace(); calmKeyboard() }
        if (main) kotlin.concurrent.thread(name = "keys") { Keys.warm(this) }
    }
}
