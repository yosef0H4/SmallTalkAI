package dev.shebang.devboard.settings

import android.content.Context
import android.content.SharedPreferences

/** The mode (letters or symbols) the keyboard was last in for each terminal app, so that one reopens in it. */
class AppProfiles(context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    /** The mode last used in [pkg]: [CODE] or [TEXT], or null when the app has none remembered. */
    fun modeFor(pkg: String): String? = prefs.getString(KEY_MODE + pkg, null)

    fun setMode(pkg: String, mode: String) {
        if (pkg.isEmpty()) return
        prefs.edit().putString(KEY_MODE + pkg, mode).apply()
    }

    companion object {
        const val TEXT = "text"
        const val CODE = "code"
        private const val FILE = "app_profiles"
        private const val KEY_MODE = "mode:"
    }
}
