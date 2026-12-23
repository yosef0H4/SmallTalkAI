package ai.smalltalk.android

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/** "Read aloud" for text selected in any app. */
class ReadAloudActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val text = intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString().orEmpty()
        if (text.isNotBlank()) {
            if (Prefs(this).canRead) Speaker.read(this, text)
            // Without a voice, the Reader page keeps the text and says what is missing.
            else startActivity(Intent(this, SetupActivity::class.java).setAction(Intent.ACTION_SEND).setType("text/plain")
                .putExtra(Intent.EXTRA_TEXT, text))
        }
        finish()
    }
}
