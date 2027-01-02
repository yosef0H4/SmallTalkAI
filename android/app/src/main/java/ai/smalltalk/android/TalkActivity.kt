package ai.smalltalk.android

import android.annotation.SuppressLint
import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.content.Intent
import android.graphics.Typeface
import android.graphics.drawable.InsetDrawable
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import org.json.JSONObject

/**
 * Type to talk: for people who can't speak, face to face. One press says a quick sentence, and what is typed is said by
 * the phone's speaker. The words also stand here in large letters, to show them. The sentences, the voice and its rules
 * are the shared code's; suggestions and corrections are the business of the user's own keyboard.
 */
class TalkActivity : Activity() {
    private lateinit var ui: Ui
    private lateinit var drawn: Pair<Palette, String>
    private lateinit var typed: EditText
    private lateinit var status: TextView
    private lateinit var speak: PushButton
    private lateinit var stop: ImageView
    private lateinit var words: TextView
    private lateinit var save: View
    private lateinit var again: View
    private lateinit var enlarge: View
    private lateinit var sentences: Flow
    private lateinit var large: TextView
    private lateinit var menu: SentenceMenu
    private lateinit var settings: View
    private val audio by lazy { getSystemService(AUDIO_SERVICE) as AudioManager }
    private val phrases = ArrayList<String>()
    private val waiting = ArrayDeque<String>()
    private var said = ""
    private var overLock = false
    private var problem = ""

    private val follow: () -> Unit = { refresh() }
    /** Music goes quiet while the phone talks. */
    private val focus by lazy {
        AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK).setAudioAttributes(Speaker.ATTRIBUTES).build()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        volumeControlStream = AudioManager.STREAM_MUSIC
        said = savedInstanceState?.getString(SAID).orEmpty()
        build()
        savedInstanceState?.getString(TYPED)?.let { typed.append(it) }
        come(intent, fresh = savedInstanceState == null)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        come(intent, fresh = true)
    }

    override fun onSaveInstanceState(state: Bundle) {
        super.onSaveInstanceState(state)
        state.putString(SAID, said)
        state.putString(TYPED, typed.text.toString())
    }

    /** Only a window that was opened over the lock screen stays there: a conversation is nobody else's business. */
    private fun come(intent: Intent, fresh: Boolean) {
        overLock = (getSystemService(KEYGUARD_SERVICE) as KeyguardManager).isKeyguardLocked
        setShowWhenLocked(overLock)
        settings.visibility = if (overLock) View.GONE else View.VISIBLE
        if (overLock && fresh) {
            // It may have been open before the phone was locked.
            menu.close()
            enlarge(false)
            said = ""
            typed.text.clear()
        }
        fill()
        refresh()
        val sentence = intent.getStringExtra(SENTENCE)
        // Other apps can open this window too, and only the user's own sentences are said for them.
        if (fresh && sentence != null && sentence in phrases) say(sentence)
    }

    /** The colours and the language can change in Settings while this window is open. */
    private fun look() = Prefs(this).let { Palette.of(this, it) to it.uiLanguage }

    override fun onStart() {
        super.onStart()
        if (look() != drawn) recreate()
        Speaker.needed = true
        Speaker.observers += follow
        fill()
        if (Prefs(this).canRead(say = true)) {
            Speaker.warm(this, say = true)
            QuickSentences.make(this) { Speaker.needed }
        }
        refresh()
    }

    override fun onResume() {
        super.onResume()
        typed.requestFocus()
    }

    override fun onStop() {
        Speaker.needed = false
        Speaker.observers -= follow
        if (isFinishing) hush()
        else if (overLock) finish()
        super.onStop()
    }

    override fun onDestroy() {
        if (isFinishing) hush()
        super.onDestroy()
    }

    // ---- Talking ----

    private fun say(text: String) {
        val next = text.trim()
        if (next.isEmpty()) return
        problem = ""
        if (Speaker.busyTalking && Prefs(this).finishFirst) waiting += next else {
            hush()
            start(next)
        }
        refresh()
    }

    private fun start(text: String) {
        said = text
        audio.requestAudioFocus(focus)
        // Nobody would hear it. The volume bar says so at once and can be dragged.
        if (audio.getStreamVolume(AudioManager.STREAM_MUSIC) == 0)
            audio.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_SAME, AudioManager.FLAG_SHOW_UI)
        Speaker.read(applicationContext, text, say = true) { failure ->
            val next = if (failure == null) waiting.removeFirstOrNull() else null
            if (failure != null && failure != "cancelled") problem = Strings(this).readingError(failure)
            if (next != null) start(next) else {
                waiting.clear()
                audio.abandonAudioFocusRequest(focus)
            }
            refresh()
        }
    }

    private fun hush() {
        waiting.clear()
        if (Speaker.busyTalking) Speaker.stop()
    }

    private fun speakTyped() {
        val text = typed.text.toString()
        if (text.isBlank()) return
        typed.text.clear()
        say(text)
    }

    // ---- What is shown ----

    private fun refresh() {
        if (!::ui.isInitialized) return
        val talking = Speaker.busyTalking
        // Its place is always there, so the sentences do not move under a finger.
        words.text = said.ifEmpty { ui.t("android.talk.shown") }
        words.setTextColor(if (said.isEmpty()) ui.palette.off else ui.palette.ink)
        words.typeface = if (said.isEmpty()) Typeface.DEFAULT else Typeface.DEFAULT_BOLD
        large.text = said
        for (tool in listOf(again, enlarge)) tool.visibility = if (said.isEmpty()) View.GONE else View.VISIBLE
        save.visibility = if (overLock || said.isEmpty() || phrases.any { it.trim() == said }) View.GONE else View.VISIBLE
        stop.isEnabled = talking
        stop.setImageDrawable(Glyph(this, R.drawable.key_stop, if (talking) ui.palette.red else ui.palette.off, 24))
        val note = when {
            problem.isNotEmpty() -> problem
            !Prefs(this).canRead(say = true) -> ui.t("android.reader.noVoice")
            audio.getStreamVolume(AudioManager.STREAM_MUSIC) == 0 -> ui.t("android.talk.silent")
            talking && Speaker.state == Speaker.State.PREPARING -> ui.t("android.reader.preparing")
            else -> ""
        }
        status.text = note
        status.visibility = if (note.isEmpty()) View.GONE else View.VISIBLE
    }

    /** The sentences can change in Settings while this window is open. */
    private fun fill() {
        val now = QuickSentences.all().map { it.first }
        val shown = now.size + if (overLock) 0 else 1
        if (now == phrases && sentences.childCount == shown) return
        phrases.clear()
        phrases += now
        sentences.removeAllViews()
        for (phrase in now) sentences.addView(ui.button(phrase) { say(phrase) }.apply {
            gravity = Gravity.START or Gravity.CENTER_VERTICAL
            textDirection = View.TEXT_DIRECTION_FIRST_STRONG
            // Over the lock screen a slow press just speaks: changing things is for the owner of the phone.
            if (!overLock) {
                setOnLongClickListener { menu.offer(phrase); true }
                accessibilityDelegate = object : View.AccessibilityDelegate() {
                    override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                        super.onInitializeAccessibilityNodeInfo(host, info)
                        info.addAction(AccessibilityNodeInfo.AccessibilityAction(AccessibilityNodeInfo.ACTION_LONG_CLICK, ui.t("win.sentence_change")))
                    }
                }
            }
        })
        // Not everybody can hold a button, or would find out.
        if (!overLock) sentences.addView(ui.button(ui.t("android.talk.edit"), R.drawable.key_settings) {
            startActivity(Intent(this, SetupActivity::class.java).setAction(SetupActivity.SENTENCES))
        })
    }

    private fun build() {
        drawn = look()
        ui = Ui(this, drawn.first, Strings(this))
        val palette = ui.palette
        val title = TitleBar(ui, ui.t("win.say")).apply {
            icon(Glyph(context, R.drawable.key_say, palette.onBlue, 24))
            settings = button(R.drawable.key_settings, ui.t("android.talk.settings")) {
                startActivity(Intent(this@TalkActivity, SetupActivity::class.java).setAction(SetupActivity.TALK))
            }
            button(R.drawable.key_close, ui.t("android.setup.close")) { finish() }
        }
        words = ui.text("", 26f, bold = true).apply {
            maxLines = 4
            gravity = Gravity.CENTER_VERTICAL
            textDirection = View.TEXT_DIRECTION_FIRST_STRONG
            setAutoSizeTextTypeUniformWithConfiguration(14, 26, 1, TypedValue.COMPLEX_UNIT_SP)
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            contentDescription = null
            setOnClickListener { if (said.isNotEmpty()) enlarge(true) }
        }
        fun tool(icon: Int, label: String, press: () -> Unit) = ImageView(this).apply {
            setImageDrawable(Glyph(context, icon, palette.ink, 20))
            scaleType = ImageView.ScaleType.CENTER
            background = InsetDrawable(Bevel(context, palette, follows = true), dp(3))
            contentDescription = ui.t(label)
            isFocusable = true
            accessibilityDelegate = named(android.widget.Button::class.java)
            setOnClickListener { press() }
        }
        save = tool(R.drawable.key_pin, "say.save_phrase") { change("", said, null) }
        again = tool(R.drawable.key_repeat, "android.key.again") { say(said) }
        enlarge = tool(R.drawable.key_size, "android.talk.large") { enlarge(true) }
        val shown = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            background = Bevel(context, palette, palette.field, Bevel.Look.SUNKEN)
            setPaddingRelative(dp(12), dp(6), dp(4), dp(6))
            addView(words, LinearLayout.LayoutParams(0, dp(72), 1f))
            addView(save, LinearLayout.LayoutParams(dp(TOUCH), dp(TOUCH)))
            addView(again, LinearLayout.LayoutParams(dp(TOUCH), dp(TOUCH)))
            addView(enlarge, LinearLayout.LayoutParams(dp(TOUCH), dp(TOUCH)))
        }
        sentences = Flow(this)
        status = ui.text("", 14f, palette.heading, bold = true).apply {
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            setPadding(0, dp(4), 0, dp(4))
            setOnClickListener { if (!overLock && !Prefs(context).canRead(say = true)) startActivity(Intent(context, SetupActivity::class.java).setAction(SetupActivity.VOICES)) }
        }
        typed = EditText(this).apply {
            background = Bevel(context, palette, palette.field, Bevel.Look.SUNKEN)
            setTextColor(palette.ink)
            setHintTextColor(palette.off)
            hint = ui.t("say.text")
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            typeface = Typeface.DEFAULT
            minimumHeight = dp(TOUCH + 4)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            // Enter speaks, long texts still wrap, and the user's keyboard corrects and suggests as everywhere.
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
            imeOptions = EditorInfo.IME_ACTION_SEND or EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_EXTRACT_UI
            setHorizontallyScrolling(false)
            maxLines = 4
            textDirection = View.TEXT_DIRECTION_FIRST_STRONG
            textAlignment = View.TEXT_ALIGNMENT_VIEW_START
            id = R.id.type
            setOnEditorActionListener { _, _, event ->
                if (event == null || event.action == android.view.KeyEvent.ACTION_DOWN) speakTyped()
                true
            }
        }
        speak = ui.button(ui.t("say.speak"), R.drawable.key_say, main = true) { speakTyped() }
        // Always in the same place, so it can be hit without looking.
        stop = tool(R.drawable.key_stop, "android.reader.stop") { hush() }
        val body = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(8), dp(8), dp(8), dp(8))
            addView(shown, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(8) })
            addView(ScrollView(context).apply { addView(sentences, FrameLayout.LayoutParams(-1, -2)) }, LinearLayout.LayoutParams(-1, 0, 1f))
            addView(status, LinearLayout.LayoutParams(-1, -2))
            addView(LinearLayout(context).apply {
                gravity = Gravity.BOTTOM
                addView(typed, LinearLayout.LayoutParams(0, -2, 1f))
                addView(stop, LinearLayout.LayoutParams(dp(TOUCH + 4), dp(TOUCH + 4)).apply { marginStart = dp(4) })
                addView(speak, LinearLayout.LayoutParams(-2, dp(TOUCH + 4)).apply { marginStart = dp(4) })
            }, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(4) })
        }
        large = ui.text("", 40f, bold = true).apply {
            setBackgroundColor(palette.field)
            gravity = Gravity.CENTER
            textAlignment = View.TEXT_ALIGNMENT_CENTER
            textDirection = View.TEXT_DIRECTION_FIRST_STRONG
            visibility = View.GONE
            addOnLayoutChangeListener { _, left, _, right, _, oldLeft, _, oldRight, _ -> if (right - left != oldRight - oldLeft) post(::fit) }
            setOnClickListener { enlarge(false) }
        }
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(palette.face)
            addView(title, LinearLayout.LayoutParams(-1, -2))
            addView(body, LinearLayout.LayoutParams(-1, 0, 1f))
        }
        menu = SentenceMenu(ui, ::say, ::change) { on -> cover(if (on) menu::close else null) }
        val root = FrameLayout(this).apply {
            layoutDirection = if (ui.strings.arabic) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR
            setBackgroundColor(palette.face)
            addView(column, FrameLayout.LayoutParams(-1, -1))
            addView(large, FrameLayout.LayoutParams(-1, -1))
        }
        val side = dp(10)
        root.setOnApplyWindowInsetsListener { _, insets ->
            val (left, top, right, bottom) = edges(insets)
            // The title's blue goes on behind the clock.
            title.setPadding(left + if (ui.strings.arabic) dp(2) else side, top, right + if (ui.strings.arabic) side else dp(2), 0)
            column.setPadding(0, 0, 0, bottom)
            body.setPadding(left + dp(8), dp(8), right + dp(8), dp(8))
            for (cover in listOf(large, menu)) {
                cover.setPadding(left + dp(16), dp(16), right + dp(16), bottom + dp(16))
                (cover.layoutParams as FrameLayout.LayoutParams).topMargin = top
                cover.requestLayout()
            }
            insets
        }
        root.addView(menu, FrameLayout.LayoutParams(-1, -1))
        setContentView(root)
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
            window.insetsController?.setSystemBarsAppearance(0, WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS)
        }
    }

    @Suppress("DEPRECATION")
    private fun edges(insets: WindowInsets): List<Int> {
        if (Build.VERSION.SDK_INT < 30) return List(4) { 0 }
        val all = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
        return listOf(all.left, all.top, all.right, all.bottom)
    }

    /** As large as the screen allows without breaking a word in two. */
    private fun fit() {
        val room = large.width - large.paddingLeft - large.paddingRight
        if (room <= 0 || said.isEmpty()) return
        val paint = android.text.TextPaint(large.paint).apply { textSize = 100f }
        val widest = said.split(Regex("\\s+")).maxOf(paint::measureText)
        val most = minOf(dp(120), (room * 98 / widest).toInt()).coerceAtLeast(dp(20))
        large.setAutoSizeTextTypeUniformWithConfiguration(dp(16), most, maxOf(1, dp(1)), TypedValue.COMPLEX_UNIT_PX)
    }

    /** The whole screen for the words, for a loud place or someone who does not hear well. */
    private fun enlarge(on: Boolean) {
        large.visibility = if (on) View.VISIBLE else View.GONE
        if (on) fit()
        cover(if (on) ({ enlarge(false) }) else null)
    }

    /** Something fills the window until [leave], which Back does too. */
    private fun cover(leave: (() -> Unit)?) {
        uncover = leave
        if (Build.VERSION.SDK_INT >= 33) {
            val dispatcher = onBackInvokedDispatcher
            back?.let(dispatcher::unregisterOnBackInvokedCallback)
            back = leave?.let { OnBackInvokedCallback(it) }?.also { dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, it) }
        }
        val keyboard = getSystemService(INPUT_METHOD_SERVICE) as InputMethodManager
        if (leave != null) keyboard.hideSoftInputFromWindow(typed.windowToken, 0) else {
            typed.requestFocus()
            keyboard.showSoftInput(typed, 0)
        }
    }

    private var uncover: (() -> Unit)? = null
    private var back: OnBackInvokedCallback? = null

    /** The same before Android 13. */
    @Deprecated("Deprecated in Java")
    @SuppressLint("GestureBackNavigation")
    override fun onBackPressed() {
        uncover?.invoke() ?: @Suppress("DEPRECATION") super.onBackPressed()
    }

    /** Adds, changes or deletes a sentence. Returns its place, to bring it back there. */
    private fun change(old: String, new: String, at: Int?): Int? {
        val place = runCatching { Native.ask("say-change", JSONObject().put("old", old).put("new", new).put("at", at)).getInt("ok") }
            .onFailure {
                Log.add(this, "Saving a sentence failed: ${it.message}")
                problem = ui.t("notice.deliveryFailed")
            }.getOrNull()
        Prefs(this).file.reload(force = true)
        TalkWidget.refresh(this)
        fill()
        refresh()
        QuickSentences.make(this) { Speaker.needed }
        return place
    }

    companion object {
        private const val SAID = "said"
        private const val TYPED = "typed"
        const val SENTENCE = "sentence"

        /** With [sentence], it is said at once. */
        fun intent(context: Context, sentence: String? = null): Intent =
            Intent(context, TalkActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).putExtra(SENTENCE, sentence)
    }
}

/** Buttons beside each other, as many as fit in a row. A row's rest is shared, so nothing has a ragged end. */
class Flow(context: Context) : ViewGroup(context) {
    private val gap = dp(6)

    private fun rows(width: Int): List<List<View>> {
        val rows = ArrayList<ArrayList<View>>()
        var room = -1
        for (index in 0 until childCount) {
            val child = getChildAt(index)
            child.measure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.AT_MOST), MeasureSpec.UNSPECIFIED)
            if (room < child.measuredWidth) {
                rows += ArrayList<View>()
                room = width
            }
            rows.last() += child
            room -= child.measuredWidth + gap
        }
        return rows
    }

    override fun onMeasure(widthSpec: Int, heightSpec: Int) {
        val width = MeasureSpec.getSize(widthSpec)
        var height = 0
        for (row in rows(width)) {
            val rest = (width - row.sumOf { it.measuredWidth } - gap * (row.size - 1)) / row.size
            for (child in row) child.measure(MeasureSpec.makeMeasureSpec(child.measuredWidth + rest, MeasureSpec.EXACTLY), MeasureSpec.UNSPECIFIED)
            val tall = row.maxOf { it.measuredHeight }
            for (child in row) child.measure(MeasureSpec.makeMeasureSpec(child.measuredWidth, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(tall, MeasureSpec.EXACTLY))
            height += tall + gap
        }
        setMeasuredDimension(width, height)
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val width = r - l
        var x = 0
        var y = 0
        for (index in 0 until childCount) {
            val child = getChildAt(index)
            if (x > 0 && x + child.measuredWidth > width) {
                x = 0
                y += getChildAt(index - 1).measuredHeight + gap
            }
            val left = if (layoutDirection == LAYOUT_DIRECTION_RTL) width - x - child.measuredWidth else x
            child.layout(left, y, left + child.measuredWidth, y + child.measuredHeight)
            x += child.measuredWidth + gap
        }
    }
}
