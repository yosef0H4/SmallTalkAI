package ai.smalltalk.android

import android.app.Activity
import android.app.PendingIntent
import android.app.StatusBarManager
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.os.Build
import android.service.quicksettings.TileService
import android.view.View
import android.widget.RemoteViews
import android.widget.RemoteViewsService
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** The quick ways into Type to talk: the quick settings, the home screen, and an icon of its own. */
object TalkDoors {
    private fun icon(context: Context) = ComponentName(context, "ai.smalltalk.android.TalkIcon")
    private fun iconShown(context: Context) =
        context.packageManager.getComponentEnabledSetting(icon(context)) == PackageManager.COMPONENT_ENABLED_STATE_ENABLED

    /** What Settings can offer on this phone. */
    fun state(context: Context): JSONObject = JSONObject().put("icon", iconShown(context)).put("tile", Build.VERSION.SDK_INT >= 33)
        .put("widget", context.getSystemService(AppWidgetManager::class.java)?.isRequestPinAppWidgetSupported == true)

    /** Android asks whether the tile may be added. */
    fun addTile(screen: Activity) {
        if (Build.VERSION.SDK_INT < 33) return
        screen.getSystemService(StatusBarManager::class.java).requestAddTileService(ComponentName(screen, TalkTile::class.java),
            screen.getString(R.string.type_to_talk), Icon.createWithResource(screen, R.drawable.key_say), screen.mainExecutor) {}
    }

    fun addWidget(screen: Activity) {
        screen.getSystemService(AppWidgetManager::class.java).requestPinAppWidget(ComponentName(screen, TalkWidget::class.java), null, null)
    }

    fun toggleIcon(context: Context) = context.packageManager.setComponentEnabledSetting(icon(context),
        if (iconShown(context)) PackageManager.COMPONENT_ENABLED_STATE_DISABLED else PackageManager.COMPONENT_ENABLED_STATE_ENABLED,
        PackageManager.DONT_KILL_APP)
}

/** Opens Type to talk from the quick settings, also over the lock screen. */
class TalkTile : TileService() {
    override fun onClick() = open(TalkActivity.intent(this))
}

/** The quick sentences on the home screen. A press opens the window and says it, so the talk can go on there. */
class TalkWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        val strings = Strings(context)
        val views = RemoteViews(context.packageName, R.layout.talk_widget).apply {
            setInt(android.R.id.background, "setLayoutDirection", if (strings.arabic) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR)
            setTextViewText(R.id.type, strings.t("say.text"))
            setOnClickPendingIntent(R.id.type, PendingIntent.getActivity(context, 1, TalkActivity.intent(context), PendingIntent.FLAG_IMMUTABLE))
            setRemoteAdapter(R.id.sentences, Intent(context, TalkWidgetList::class.java))
            // Each row adds its own sentence, which Android only allows for one that can change.
            val mutable = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
            setPendingIntentTemplate(R.id.sentences, PendingIntent.getActivity(context, 2,
                Intent(context, TalkActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), mutable or PendingIntent.FLAG_UPDATE_CURRENT))
        }
        ids.forEach { manager.updateAppWidget(it, views) }
    }

    companion object {
        /** After the sentences or the language changed. */
        fun refresh(context: Context) {
            val manager = context.getSystemService(AppWidgetManager::class.java) ?: return
            val ids = manager.getAppWidgetIds(ComponentName(context, TalkWidget::class.java))
            if (ids.isEmpty()) return
            TalkWidget().onUpdate(context, manager, ids)
            manager.notifyAppWidgetViewDataChanged(ids, R.id.sentences)
        }
    }
}

class TalkWidgetList : RemoteViewsService() {
    override fun onGetViewFactory(intent: Intent) = object : RemoteViewsFactory {
        private var phrases = emptyList<String>()
        override fun onCreate() {}
        override fun onDestroy() {}
        override fun onDataSetChanged() {
            phrases = QuickSentences.all().map { it.first }
        }
        override fun getCount() = phrases.size
        override fun getViewAt(position: Int) = RemoteViews(packageName, R.layout.talk_widget_row).apply {
            val phrase = phrases.getOrNull(position).orEmpty()
            setTextViewText(R.id.sentence, phrase)
            setOnClickFillInIntent(R.id.sentence, Intent().putExtra(TalkActivity.SENTENCE, phrase))
        }
        override fun getLoadingView() = null
        override fun getViewTypeCount() = 1
        override fun getItemId(position: Int) = position.toLong()
        override fun hasStableIds() = true
    }
}

/** The sentences for one press, and making their sound ahead. */
object QuickSentences {
    /** For Settings: {"done","total","problem"}, or nothing before the first time. */
    @Volatile var making: JSONObject? = null
        private set
    @Volatile private var working = false

    /** Each sentence, and whether its sound is ready. */
    fun all(): List<Pair<String, Boolean>> = runCatching {
        val all = Native.ask("say-phrases").getJSONObject("ok").getJSONArray("phrases")
        (0 until all.length()).map(all::getJSONObject).map { it.getString("text") to it.getBoolean("ready") }
    }.getOrDefault(emptyList())

    /** Makes what is missing. With [wanted] nobody asked for it: it ends when that turns false, and costs no money. */
    fun make(context: Context, wanted: (() -> Boolean)? = null) {
        if (working) return
        val missing = all().filterNot { it.second }.map { it.first }
        if (missing.isEmpty()) return
        working = true
        if (wanted == null) making = progress(0, missing.size, null)
        Speaker.keep(context, missing, free = wanted != null, wanted = wanted ?: { true }, ended = { working = false }) { done, problem ->
            if (wanted == null) making = progress(done, missing.size, problem)
        }
    }

    private fun progress(done: Int, total: Int, problem: String?) =
        JSONObject().put("done", done).put("total", total).put("problem", problem ?: JSONObject.NULL)
}

/** The sound of one part of a sentence, in the file format of reader-core's phrases.rs: the rate, then the samples. */
object KeptSound {
    fun load(file: File): Pair<Int, ShortArray>? = runCatching {
        val bytes = ByteBuffer.wrap(file.readBytes()).order(ByteOrder.LITTLE_ENDIAN)
        val rate = bytes.getInt()
        rate to ShortArray(bytes.remaining() / 2).also { bytes.asShortBuffer().get(it) }
    }.getOrNull()?.takeIf { it.first > 0 }

    /** Fails quietly when the folder is gone: the voice was changed meanwhile. */
    fun store(file: File, rate: Int, parts: List<ShortArray>) {
        val bytes = ByteBuffer.allocate(4 + 2 * parts.sumOf { it.size }).order(ByteOrder.LITTLE_ENDIAN).putInt(rate)
        for (part in parts) for (sample in part) bytes.putShort(sample)
        val unfinished = File(file.path + ".part")
        runCatching {
            unfinished.writeBytes(bytes.array())
            check(unfinished.renameTo(file))
        }
    }
}
