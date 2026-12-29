package com.omarchy.connect

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Log
import com.omarchy.connect.protocol.PacketBody

/**
 * Target for Android's ACTION_SEND share sheet (links, text snippets, and files).
 */
class ShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        handleShareIntent(intent)
        finish()
    }

    private fun handleShareIntent(intent: Intent?) {
        if (intent?.action != Intent.ACTION_SEND) return
        val sharedText = intent.getStringExtra(Intent.EXTRA_TEXT)
        if (!sharedText.isNullOrBlank()) {
            val isUrl = sharedText.startsWith("http://") || sharedText.startsWith("https://")
            val packet = PacketBody.Share(
                kind = if (isUrl) "url" else "text",
                content = sharedText,
                title = intent.getStringExtra(Intent.EXTRA_SUBJECT),
            )
            // TODO: Enqueue `packet` to the foreground QUIC transport service.
            Log.d(TAG, "Share text queued (${packet.kind})")
            return
        }

        val streamUri: Uri? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_STREAM)
        }
        if (streamUri != null) {
            // TODO: Stream content resolver FD over QUIC `STREAM_TAG_FILE` (0x02).
            Log.d(TAG, "Share file URI queued: $streamUri")
        }
    }

    companion object {
        private const val TAG = "OmarchyShareActivity"
    }
}
