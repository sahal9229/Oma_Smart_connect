package com.omarchy.connect.receiver

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.provider.Telephony
import android.util.Log
import com.omarchy.connect.protocol.PacketBody

/**
 * Skeleton BroadcastReceiver for forwarding incoming SMS messages to Omarchy Connect.
 * Only active if the user grants RECEIVE_SMS.
 */
class SmsReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION) return
        val messages = Telephony.Sms.Intents.getMessagesFromIntent(intent)
        for (sms in messages) {
            val sender = sms.originatingAddress.orEmpty()
            val body = sms.messageBody.orEmpty()
            val packet = PacketBody.SmsIncoming(
                threadId = sender,
                sender = sender,
                displayName = null,
                body = body,
                timestampMs = sms.timestampMillis,
            )
            // TODO: Forward `packet` over the paired QUIC control stream.
            Log.d(TAG, "Captured SMS from ${packet.sender} (${packet.body.length} chars)")
        }
    }

    companion object {
        private const val TAG = "OmarchySmsReceiver"
    }
}
