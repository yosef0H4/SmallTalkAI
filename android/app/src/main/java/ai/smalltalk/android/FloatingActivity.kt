package ai.smalltalk.android

import android.app.Activity
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService

/** Shows or hides the floating reader, or asks for the pictures its screenshot button needs. Has no window of its own. */
class FloatingActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (intent.action == PHOTOS) {
            if (savedInstanceState == null) requestPermissions(arrayOf(FloatingReader.photos), 1)
            return
        }
        if (FloatingReader.allowed(this)) FloatingReader.toggle(this)
        else startActivity(Intent(this, SetupActivity::class.java))
        finish()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        finish()
        FloatingReader.photosAnswered(this)
    }

    companion object {
        private const val PHOTOS = "ai.smalltalk.android.PHOTOS"

        fun askForPhotos(context: Context) = context.startActivity(Intent(context, FloatingActivity::class.java).setAction(PHOTOS)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
}

/** The same switch in the quick settings. */
class FloatingTile : TileService() {
    override fun onStartListening() {
        qsTile?.apply {
            state = if (FloatingReader.shown) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            updateTile()
        }
    }

    override fun onClick() = open(Intent(this, FloatingActivity::class.java))
}

/** Closes the quick settings and opens a window of this app. */
@Suppress("DEPRECATION")
@android.annotation.SuppressLint("StartActivityAndCollapseDeprecated")
fun TileService.open(window: Intent) {
    window.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    if (Build.VERSION.SDK_INT >= 34) startActivityAndCollapse(PendingIntent.getActivity(this, 0, window, PendingIntent.FLAG_IMMUTABLE))
    else startActivityAndCollapse(window)
}
