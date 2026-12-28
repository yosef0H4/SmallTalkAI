package ai.smalltalk.android

import android.content.ComponentName
import android.content.Context
import android.os.SystemClock
import android.provider.Settings
import android.view.inputmethod.InputMethodManager

/**
 * Opens the keyboard where no text field asks for it: in a game, an emulator or a remote desktop.
 *
 * Android lets nobody but the selected keyboard do that. It then turns what is typed into presses of real keys, as the
 * app below has no field to put text into. All of it runs on the main thread.
 */
object KeyboardCall {
    /** Long enough to choose the keyboard in Android's list. */
    private const val PATIENCE = 30_000L
    /** The keyboard Android runs now, if it is one of ours. */
    private var running: KeyboardIme? = null
    private var until = 0L
    /** Told when the keyboard opened, closed or changed its height. */
    var observer: (() -> Unit)? = null
    /** Where the keys begin on the screen, while they are open. */
    var top = 0
        set(value) {
            if (field == value) return
            field = value
            observer?.invoke()
        }

    val open get() = running?.isInputViewShown == true
    val waiting get() = SystemClock.elapsedRealtime() < until

    /** Android names the chosen keyboard to everybody. */
    fun selected(context: Context) = Settings.Secure.getString(context.contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)
        ?.startsWith(context.packageName + "/") == true

    /** The keyboard with letters is switched on in Android's settings, so it can be chosen. */
    fun enabled(context: Context) = (context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager)
        .enabledInputMethodList.any { it.id == id(context) }

    fun id(context: Context): String = ComponentName(context, KeyboardIme::class.java).flattenToShortString()

    /** Opens or closes it. False when another keyboard is selected: ours then opens as soon as it is chosen. */
    fun toggle(context: Context): Boolean {
        if (open) {
            running?.requestHideSelf(0)
            return true
        }
        until = SystemClock.elapsedRealtime() + PATIENCE
        running?.answer()
        return selected(context)
    }

    fun answered() { until = 0 }

    fun started(keyboard: KeyboardIme) { running = keyboard }

    fun ended(keyboard: KeyboardIme) {
        if (running === keyboard) running = null
        observer?.invoke()
    }
}
