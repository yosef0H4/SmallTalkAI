package ai.smalltalk.android

import android.Manifest
import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ContentUris
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.database.ContentObserver
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.MediaStore
import android.view.ContextThemeWrapper
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.abs

/**
 * A small icon at the edge of every app. A tap opens one row of buttons for a few seconds.
 * Three of them are switches: one reads what is copied, text or picture. The other two open every
 * screenshot taken as usual to draw around some text, which is then read or copied at once.
 *
 * Android tells only the selected keyboard about a copy, and shows the clipboard only to it or
 * to the window with the focus. With another keyboard, the icon therefore looks for itself: it is
 * told that the screen was touched somewhere, and takes the focus for an instant soon after.
 *
 * It needs no service. Android keeps the app alive while the icon is on screen, and nothing
 * runs once it is closed. The clipboard and pictures are looked at only while their switch is on or play is pressed.
 */
@SuppressLint("StaticFieldLeak") // Holds the application context only.
object FloatingReader {
    private const val RESTING = LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_NOT_TOUCH_MODAL
    /** After a tap on Copy has landed, and after a long press has made its selection. */
    private const val LOOK_AFTER = 700L
    private val main = Handler(Looper.getMainLooper())
    private var panel: Panel? = null
    /** Where the icon was left. It always rests at one side. */
    private var atRight = true
    private var level = -1

    val shown get() = panel != null

    fun allowed(context: Context) = android.provider.Settings.canDrawOverlays(context)

    /** Android can also share only some pictures, which never include a new screenshot. */
    fun photosAllowed(context: Context) = context.checkSelfPermission(photos) == PackageManager.PERMISSION_GRANTED
    val photos get() = if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_IMAGES else Manifest.permission.READ_EXTERNAL_STORAGE

    fun toggle(context: Context) = if (shown) hide() else show(context)

    fun show(context: Context) {
        if (panel != null || !allowed(context)) return
        panel = Panel(context.applicationContext).also { it.open() }
        if (Prefs(context).floatShots != Prefs.Shots.OFF && !photosAllowed(context)) FloatingActivity.askForPhotos(context)
    }

    fun hide() {
        panel?.close()
        panel = null
    }

    /** Continues after access to pictures was answered. */
    fun photosAnswered(context: Context) {
        if (!photosAllowed(context)) Prefs(context).floatShots = Prefs.Shots.OFF
        show(context)
        panel?.photosAnswered(photosAllowed(context))
    }

    private class Panel(private val app: Context) {
        private val prefs = Prefs(app)
        private val strings = Strings(app)
        private val palette = Palette.of(app, prefs)
        private val context = ContextThemeWrapper(app, R.style.Retro)
        private val windows = app.getSystemService(Context.WINDOW_SERVICE) as WindowManager
        private val clipboard = app.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        private val slop = ViewConfiguration.get(app).scaledTouchSlop
        private var picker: View? = null
        private var watcher: ContentObserver? = null
        /** The newest screenshot already seen, so only later ones open. */
        private var seen = 0L
        private var taken = 0L
        /** Raised by every start and cancel, so an answer for older work is thrown away. */
        private var job = 0
        /** What was last taken from the clipboard, so play repeats [words] until something new is copied. */
        private var copied: String? = null
        private var words = ""
        /** A copied picture that was not recognized yet. */
        private var copiedPicture: Uri? = null
        /** Only what was copied after this is new. */
        private var copiedAt = System.currentTimeMillis()
        /** A double tap must not pause what its first tap has just started. */
        private var startedAt = 0L
        private val copies = ClipboardManager.OnPrimaryClipChangedListener { if (fresh()) read() }
        private var focused: (() -> Unit)? = null
        private val follow: () -> Unit = { refresh() }

        private fun dp(value: Float) = (value * app.resources.displayMetrics.density).toInt()

        private val place = LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT,
            LayoutParams.TYPE_APPLICATION_OVERLAY, RESTING, PixelFormat.TRANSLUCENT).apply {
            title = "SmallTalkAI reader"
            if (Build.VERSION.SDK_INT >= 34) setCanPlayMoveAnimation(false)
        }

        private val previous = button(android.R.drawable.ic_media_previous, "android.reader.previous") { Speaker.skip(app, -1) }
        private val play = button(android.R.drawable.ic_media_play, "android.float.play") { playOrPause() }
        private val next = button(android.R.drawable.ic_media_next, "android.reader.next") { Speaker.skip(app, 1) }
        private val paste = button(R.drawable.key_paste, "android.float.copies") {
            prefs.floatCopies = !prefs.floatCopies
            listen()
            refresh()
        }
        private val stop = button(R.drawable.key_stop, "android.reader.stop") { Speaker.stop() }
        private val shotRead = button(R.drawable.key_screenshot, "android.float.screenshot") { shots(Prefs.Shots.READ) }
        private val shotCopy = button(R.drawable.key_screenshot_copy, "android.float.screenshotCopy") { shots(Prefs.Shots.COPY) }
        private val shrinkNow = button(R.drawable.key_minimize, "android.float.fold") { open(icon) }

        private val row = LinearLayout(context).apply { layoutDirection = View.LAYOUT_DIRECTION_LTR }

        /** Play is always where the icon was, so a double tap reads. */
        private fun arrange() {
            row.removeAllViews()
            for (key in if (atRight) listOf(stop, shrinkNow, shotCopy, shotRead, previous, next, paste, play) else listOf(play, paste, previous, next, shotRead, shotCopy, shrinkNow, stop))
                row.addView(key, LinearLayout.LayoutParams(dp(44f), dp(44f)))
        }

        private val icon = ImageView(context).apply {
            setImageResource(R.mipmap.ic_launcher)
            contentDescription = strings.t("android.float.unfold")
            alpha = 0.6f
            // A comfortable target around a small picture.
            setPadding(dp(6f), dp(6f), dp(6f), dp(6f))
            setOnClickListener {
                open(row)
                if (prefs.floatCopies) withFocus {
                    val found = fresh()
                    focus(false)
                    if (found) {
                        startedAt = SystemClock.uptimeMillis()
                        read()
                    }
                }
            }
        }
        private val shrink = Runnable { open(icon) }

        /** Shown while the icon is carried. Dropping it here closes the reader. */
        private val bin = ImageView(context).apply {
            setImageResource(R.drawable.key_close)
            scaleType = ImageView.ScaleType.CENTER
            imageTintList = ColorStateList.valueOf(palette.ink)
            background = Bevel(palette, palette.raised, dp(1f).toFloat())
        }
        private var overBin = false

        private fun showBin() {
            if (bin.parent != null) return
            windows.addView(bin, LayoutParams(dp(64f), dp(64f), LayoutParams.TYPE_APPLICATION_OVERLAY,
                RESTING or LayoutParams.FLAG_NOT_TOUCHABLE, PixelFormat.TRANSLUCENT).apply {
                title = "SmallTalkAI close"
                gravity = Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL
                y = dp(56f)
            })
        }

        /** The finger decides, with room around the target, because the icon is held at its edge. */
        private fun aim(x: Float, y: Float) {
            if (bin.width == 0) return
            val at = IntArray(2).also(bin::getLocationOnScreen)
            val room = dp(28f)
            val over = x > at[0] - room && x < at[0] + bin.width + room && y > at[1] - room && y < at[1] + bin.height + room
            if (over == overBin) return
            overBin = over
            (bin.background as Bevel).run {
                sunken = over
                fill(if (over) palette.ink else palette.raised)
            }
            bin.imageTintList = ColorStateList.valueOf(if (over) palette.paper else palette.ink)
            if (over) root.performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS)
        }

        private fun hideBin() {
            if (bin.parent != null) windows.removeViewImmediate(bin)
            overBin = false
            (bin.background as Bevel).run {
                sunken = false
                fill(palette.raised)
            }
            bin.imageTintList = ColorStateList.valueOf(palette.ink)
        }

        private val root = object : FrameLayout(context) {

            override fun onWindowFocusChanged(has: Boolean) {
                super.onWindowFocusChanged(has)
                if (has) focused?.let {
                    focused = null
                    post(it)
                }
            }

            /** The icon rests on the edge, where dragging it would otherwise count as Android's swipe back. */
            override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
                super.onLayout(changed, left, top, right, bottom)
                systemGestureExclusionRects = listOf(android.graphics.Rect(0, 0, width, height))
            }

            private var startX = 0f
            private var startY = 0f
            private var from = 0
            private var dragging = false

            override fun dispatchTouchEvent(event: MotionEvent): Boolean {
                when (event.actionMasked) {
                    // A touch in the app below puts the buttons away.
                    MotionEvent.ACTION_OUTSIDE -> {
                        if (icon.parent == null) shrink.run()
                        main.removeCallbacks(look)
                        if (glances) main.postDelayed(look, LOOK_AFTER)
                    }
                    // They stay for as long as a finger is on them.
                    MotionEvent.ACTION_DOWN -> {
                        main.removeCallbacks(shrink)
                        startX = event.rawX
                        startY = event.rawY
                        from = place.y
                        dragging = false
                    }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> linger()
                }
                return super.dispatchTouchEvent(event)
            }

            /** A tap belongs to the button under it. Once the finger moves, it moves the whole window instead. */
            override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
                if (event.actionMasked == MotionEvent.ACTION_MOVE &&
                    (abs(event.rawX - startX) > slop || abs(event.rawY - startY) > slop)) dragging = true
                return dragging
            }

            private fun carry(event: MotionEvent) {
                level = from + (event.rawY - startY).toInt()
                move(((event.rawX - startX) * if (atRight) -1 else 1).toInt())
                aim(event.rawX, event.rawY)
            }

            @SuppressLint("ClickableViewAccessibility")
            override fun onTouchEvent(event: MotionEvent): Boolean {
                when (event.actionMasked) {
                    MotionEvent.ACTION_MOVE -> if (dragging || abs(event.rawX - startX) > slop || abs(event.rawY - startY) > slop) {
                        dragging = true
                        showBin()
                        carry(event)
                    }
                    // It then rests at the nearer side.
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> if (dragging) {
                        dragging = false
                        // Where the finger left counts, even if a slow phone showed none of the way there.
                        if (event.actionMasked == MotionEvent.ACTION_UP) carry(event)
                        val dropped = overBin && event.actionMasked == MotionEvent.ACTION_UP
                        hideBin()
                        if (dropped) {
                            level = from
                            post { hide() }
                            return true
                        }
                        val side = atRight
                        val middle = place.x + width / 2
                        if (middle > app.resources.displayMetrics.widthPixels / 2) atRight = !atRight
                        if (side != atRight && row.parent != null) arrange()
                        move()
                    }
                }
                return true
            }

            override fun dispatchKeyEvent(event: KeyEvent): Boolean {
                if (event.keyCode != KeyEvent.KEYCODE_BACK) return super.dispatchKeyEvent(event)
                if (event.action == KeyEvent.ACTION_UP) focus(false)
                return true
            }

            override fun onConfigurationChanged(next: android.content.res.Configuration) {
                super.onConfigurationChanged(next)
                post { move() }
            }
        }

        private fun button(image: Int, label: String, press: () -> Unit) = ImageView(context).apply {
            setImageResource(image)
            imageTintList = ColorStateList.valueOf(palette.ink)
            scaleType = ImageView.ScaleType.CENTER
            contentDescription = strings.t(label)
            background = Bevel(palette, palette.raised, dp(1f).toFloat())
            setOnClickListener { press() }
        }

        private fun move(aside: Int = 0) {
            val height = app.resources.displayMetrics.heightPixels
            if (level < 0) level = height / 3
            level = level.coerceIn(0, (height - dp(44f)).coerceAtLeast(0))
            place.gravity = Gravity.TOP or if (atRight) Gravity.RIGHT else Gravity.LEFT
            place.x = aside.coerceIn(0, (app.resources.displayMetrics.widthPixels - root.width).coerceAtLeast(0))
            place.y = level
            if (root.isAttachedToWindow) windows.updateViewLayout(root, place) else windows.addView(root, place)
        }

        fun open() {
            Speaker.observers += follow
            listen()
            if (prefs.floatShots != Prefs.Shots.OFF && photosAllowed(app)) watch()
            refresh()
            open(icon)
        }

        fun close() {
            job++
            Speaker.stop()
            Speaker.observers -= follow
            clipboard.removePrimaryClipChangedListener(copies)
            main.removeCallbacksAndMessages(null)
            watcher?.let(app.contentResolver::unregisterContentObserver)
            watcher = null
            picker?.let(windows::removeView)
            picker = null
            hideBin()
            if (root.isAttachedToWindow) windows.removeView(root)
        }

        /** Shows the icon or the buttons. */
        private fun open(wanted: View) {
            // Touches elsewhere put the buttons away and may have copied something. Without either, the icon never wakes the app.
            place.flags = if (wanted === icon && !prefs.floatCopies) RESTING else RESTING or LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH
            root.alpha = 1f
            if (root.getChildAt(0) !== wanted) {
                root.removeAllViews()
                if (wanted === row) arrange()
                val size = if (wanted === icon) dp(44f) else -2
                // Held to the resting side, so nothing jumps while the window changes its width.
                root.addView(wanted, FrameLayout.LayoutParams(size, size, if (atRight) Gravity.RIGHT else Gravity.LEFT))
            }
            move()
            linger()
        }

        /** The buttons go away by themselves after the last touch. */
        private fun linger() {
            main.removeCallbacks(shrink)
            if (icon.parent == null) main.postDelayed(shrink, 6000)
        }

        /** Unseen, but still a window: Android freezes an app the moment its last one is gone. */
        private fun vanish() {
            open(icon)
            root.alpha = 0f
            place.flags = RESTING or LayoutParams.FLAG_NOT_TOUCHABLE
            windows.updateViewLayout(root, place)
        }

        // ---- Focus: taken only to type or to read the clipboard ----

        private fun focus(wanted: Boolean) {
            val flags = if (wanted) place.flags and LayoutParams.FLAG_NOT_FOCUSABLE.inv()
                else place.flags and LayoutParams.FLAG_ALT_FOCUSABLE_IM.inv() or LayoutParams.FLAG_NOT_FOCUSABLE
            if (place.flags == flags || !root.isAttachedToWindow) return
            place.flags = flags
            windows.updateViewLayout(root, place)
        }

        /** Android hands the clipboard only to the window that has the focus. */
        private fun withFocus(then: () -> Unit) {
            if (root.hasWindowFocus()) return then()
            focused = then
            focus(true)
        }

        /** Another keyboard is selected, so Android stays silent about copies. */
        private val glances get() = prefs.floatCopies && android.provider.Settings.Secure.getString(app.contentResolver,
            android.provider.Settings.Secure.DEFAULT_INPUT_METHOD)?.startsWith(app.packageName + "/") != true
        private val look = Runnable { glance() }
        private val giveUp = Runnable {
            focused = null
            focus(false)
        }

        /** Every copy ends with a touch. Soon after one, the focus is held just long enough to see whether something was copied. */
        private fun glance() {
            if (picker != null || focused != null || root.hasWindowFocus()) return
            // This flag leaves the keyboard of the app below alone.
            place.flags = place.flags or LayoutParams.FLAG_ALT_FOCUSABLE_IM
            main.postDelayed(giveUp, 500)
            withFocus {
                main.removeCallbacks(giveUp)
                val found = fresh()
                focus(false)
                if (found) read()
            }
        }

        private fun listen() {
            clipboard.removePrimaryClipChangedListener(copies)
            if (prefs.floatCopies) clipboard.addPrimaryClipChangedListener(copies)
        }

        /** Takes text copied since the last look. What this app copied itself is not read back. */
        private fun fresh(): Boolean {
            val time = runCatching { clipboard.primaryClipDescription }.getOrNull()?.timestamp ?: return false
            if (time <= copiedAt) return false
            copiedAt = time
            return take(again = true)
        }

        /** Makes the clipboard's text or picture the next thing to read. Without [again], only when it differs from the last. */
        private fun take(again: Boolean): Boolean {
            val clip = runCatching { clipboard.primaryClip }.getOrNull()?.takeIf { it.itemCount > 0 } ?: return false
            // Password managers and private browser windows mark their copies the same way.
            if (Build.VERSION.SDK_INT >= 33 && clip.description.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true && !prefs.readPrivate) return false
            val item = clip.getItemAt(0)
            val text = item.text?.toString()?.takeIf { it.isNotBlank() }
            val picture = item.uri?.takeIf { text == null && (clip.description.hasMimeType("image/*") ||
                runCatching { app.contentResolver.getType(it) }.getOrNull()?.startsWith("image/") == true) }
            val found = text ?: picture?.toString() ?: return false
            if (again || found != copied) {
                words = text.orEmpty()
                copiedPicture = picture
            }
            copied = found
            return true
        }

        // ---- Playing ----

        private fun playOrPause() {
            if (SystemClock.uptimeMillis() - startedAt < 700) return
            when (Speaker.state) {
                Speaker.State.READING, Speaker.State.PREPARING -> Speaker.pause()
                Speaker.State.PAUSED -> Speaker.resume()
                Speaker.State.IDLE -> withFocus {
                    take(again = false)
                    focus(false)
                    read()
                }
            }
        }

        private fun read() {
            copiedPicture?.let { picture ->
                copiedPicture = null
                return readPicture(picture)
            }
            when {
                words.isBlank() -> Unit
                prefs.canRead -> Speaker.read(app, words)
                // The app keeps the text and says what is missing.
                else -> app.startActivity(Intent(app, SetupActivity::class.java).setAction(Intent.ACTION_SEND).setType("text/plain")
                    .putExtra(Intent.EXTRA_TEXT, words).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
        }

        /** Only the buttons that do something now. */
        private fun refresh() {
            val state = Speaker.state
            val idle = state == Speaker.State.IDLE
            val waiting = idle || state == Speaker.State.PAUSED
            play.setImageResource(if (waiting) android.R.drawable.ic_media_play else android.R.drawable.ic_media_pause)
            play.contentDescription = strings.t(if (idle) "android.float.play" else if (waiting) "android.reader.resume" else "android.reader.pause")
            play.imageAlpha = if (state == Speaker.State.PREPARING) 110 else 255
            for (key in listOf(previous, next, stop)) key.visibility = if (idle) View.GONE else View.VISIBLE
            val on = watcher != null
            val shots = prefs.floatShots.takeIf { on }
            for ((key, active) in listOf(shotRead to (shots == Prefs.Shots.READ), shotCopy to (shots == Prefs.Shots.COPY), paste to prefs.floatCopies)) {
                (key.background as Bevel).apply {
                    sunken = active
                    fill(if (active) palette.titleBar else palette.raised)
                }
                key.imageTintList = ColorStateList.valueOf(if (active) palette.titleInk else palette.ink)
                key.isSelected = active
            }
            // The resting icon shows it too, so it is not forgotten.
            icon.alpha = if (on) 1f else 0.6f
            icon.background = if (on) GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setStroke(dp(3f), palette.accent)
            } else null
            for (key in listOf(shotRead, shotCopy, paste)) key.visibility = if (idle) View.VISIBLE else View.GONE
        }

        // ---- Screenshots ----

        /** The two switches exclude each other. Pressing the active one turns it off. */
        private fun shots(wanted: Prefs.Shots) {
            val off = watcher != null && prefs.floatShots == wanted
            prefs.floatShots = if (off) Prefs.Shots.OFF else wanted
            if (off) unwatch() else watch()
            refresh()
        }

        private fun watch() {
            if (watcher != null) return
            if (!photosAllowed(app)) return FloatingActivity.askForPhotos(app)
            seen = newest() ?: 0
            watcher = object : ContentObserver(main) {
                // Told several times for one picture, and for every other picture too.
                override fun onChange(self: Boolean, uri: Uri?) {
                    if (watcher == null) return
                    // Never without the icon on screen, for example after its permission was taken away.
                    if (!allowed(app) || !root.isAttachedToWindow) return hide()
                    val found = newest() ?: return
                    if (found <= seen) return
                    seen = found
                    // Apps can hide the icon for a while. What was taken then is not opened afterwards.
                    if (System.currentTimeMillis() / 1000 - taken > 15) return
                    // The models load while the picture opens and the box is drawn.
                    if (prefs.canRecognize) {
                        Opener.warm(app, prefs)
                        if (prefs.floatShots == Prefs.Shots.READ) Speaker.warm(app)
                    }
                    choose(ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, found))
                }
            }.also { app.contentResolver.registerContentObserver(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true, it) }
            refresh()
        }

        private fun unwatch() {
            watcher?.let(app.contentResolver::unregisterContentObserver)
            watcher = null
            refresh()
        }

        fun photosAnswered(allowed: Boolean) = if (allowed) watch() else refresh()

        private fun newest(): Long? = runCatching {
            app.contentResolver.query(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, arrayOf(MediaStore.Images.Media._ID, MediaStore.Images.Media.DATE_ADDED),
                "${MediaStore.Images.Media.RELATIVE_PATH} LIKE ?", arrayOf("%Screenshots%"), "${MediaStore.Images.Media._ID} DESC")?.use {
                if (!it.moveToFirst()) return@use null
                taken = it.getLong(1)
                it.getLong(0)
            }
        }.getOrNull()

        private fun choose(file: Uri) {
            val mine = ++job
            Opener.background.execute {
                val picture = runCatching {
                    ImageDecoder.decodeBitmap(ImageDecoder.createSource(app.contentResolver, file)) { decoder, _, _ ->
                        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                    }
                }.getOrNull()
                main.post {
                    if (mine != job) picture?.recycle()
                    else if (picture != null) pick(picture) else Log.add(app, "A screenshot could not be opened")
                }
            }
        }

        private fun pick(picture: Bitmap) {
            // A second screenshot takes the place of the first.
            picker?.let(windows::removeView)
            vanish()
            val bars = if (Build.VERSION.SDK_INT >= 30) windows.currentWindowMetrics.windowInsets.getInsets(android.view.WindowInsets.Type.systemBars()) else android.graphics.Insets.NONE
            val view = ScreenshotPicker(context, palette, strings, picture, bars.top, bars.bottom) { area ->
                picker?.let(windows::removeView)
                picker = null
                open(icon)
                // The picture is never recycled here: its window may still draw one last frame, which would crash.
                if (area != null) recognize(picture, area, prefs.floatShots != Prefs.Shots.COPY)
            }
            picker = view
            windows.addView(view, LayoutParams(-1, -1, LayoutParams.TYPE_APPLICATION_OVERLAY,
                LayoutParams.FLAG_LAYOUT_IN_SCREEN or LayoutParams.FLAG_LAYOUT_NO_LIMITS, PixelFormat.OPAQUE).apply {
                if (Build.VERSION.SDK_INT >= 30) {
                    setFitInsetsTypes(0)
                    layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                }
            })
        }

        private fun recognize(picture: Bitmap, area: Rect, aloud: Boolean) {
            if (!prefs.canRecognize) {
                app.startActivity(Intent(app, SetupActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                return
            }
            recognize(aloud) {
                // The whole picture would come back as itself, and recognition uses up what it gets.
                val part = Bitmap.createBitmap(picture, area.left, area.top, area.width(), area.height())
                Opener.recognize(app, prefs, if (part === picture) picture.copy(Bitmap.Config.ARGB_8888, false) else part)
            }
        }

        /** Some phones also copy every screenshot. That is not the user asking to hear all of it. */
        private fun justCaptured() = picker != null || photosAllowed(app) && newest() != null && System.currentTimeMillis() / 1000 - taken < 5

        private fun readPicture(picture: Uri) {
            if (!prefs.canRecognize || justCaptured()) return
            Speaker.warm(app)
            recognize(true) { Opener(app, prefs, strings).recognize(picture) }
        }

        private fun recognize(aloud: Boolean, work: () -> String) {
            Speaker.stop()
            val mine = ++job
            Opener.background.execute {
                val result = runCatching { work().trim() }
                main.post {
                    if (mine != job) return@post
                    val found = result.getOrNull()
                    when {
                        found == null -> Log.add(app, "Reading a picture failed: ${result.exceptionOrNull()?.message}")
                        found.isEmpty() -> Unit
                        aloud -> {
                            words = found
                            read()
                        }
                        else -> {
                            words = found
                            copied = found
                            // The clipboard stamps it a moment later.
                            copiedAt = System.currentTimeMillis() + 1000
                            clipboard.setPrimaryClip(ClipData.newPlainText("SmallTalkAI", found))
                        }
                    }
                }
            }
        }
    }
}
