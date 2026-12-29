package com.omarchy.connect.protocol

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID

const val SERVICE_TYPE = "_omarchy-connect._udp."
const val ALPN_PROTOCOL = "omarchy-connect/1"
const val DEFAULT_PORT = 53318
const val PROTOCOL_VERSION = 1
const val MAX_FRAME_SIZE = 4 * 1024 * 1024

const val STREAM_TAG_CONTROL: Byte = 0x01
const val STREAM_TAG_FILE: Byte = 0x02

/**
 * Mirrors `crates/core/src/protocol.rs`.
 * Wire encoding: 4-byte big-endian length prefix + UTF-8 JSON payload.
 */
object FrameCodec {
    fun encode(jsonUtf8: ByteArray): ByteArray {
        require(jsonUtf8.isNotEmpty() && jsonUtf8.size <= MAX_FRAME_SIZE) {
            "Invalid frame size: ${jsonUtf8.size}"
        }
        return ByteBuffer.allocate(4 + jsonUtf8.size)
            .order(ByteOrder.BIG_ENDIAN)
            .putInt(jsonUtf8.size)
            .put(jsonUtf8)
            .array()
    }
}

data class DeviceInfo(
    val id: String,
    val name: String,
    val platform: String = "android",
    val protocolVersion: Int = PROTOCOL_VERSION,
    val fingerprint: String,
    val capabilities: List<String> = listOf("clipboard", "notifications", "sms", "share", "file_transfer"),
)

data class Envelope(
    val id: String = UUID.randomUUID().toString(),
    val version: Int = PROTOCOL_VERSION,
    val timestampMs: Long = System.currentTimeMillis(),
    val senderId: String,
    val body: PacketBody,
)

sealed interface PacketBody {
    data class Hello(val device: DeviceInfo) : PacketBody
    data class PairRequest(val device: DeviceInfo, val sasCode: String) : PacketBody
    data class PairResponse(val accepted: Boolean, val device: DeviceInfo, val reason: String? = null) : PacketBody
    data class BatteryStatus(val percent: Int, val charging: Boolean) : PacketBody
    data class ClipboardUpdate(val mime: String, val text: String, val sha256Hex: String) : PacketBody
    data class Notification(
        val notificationId: String,
        val appName: String,
        val title: String,
        val body: String,
        val actions: List<String> = emptyList(),
        val dismissible: Boolean = true,
    ) : PacketBody
    data class SmsIncoming(
        val threadId: String,
        val sender: String,
        val displayName: String?,
        val body: String,
        val timestampMs: Long,
    ) : PacketBody
    data class Share(val kind: String, val content: String, val title: String? = null) : PacketBody
    data class LockCommand(val action: String = "lock") : PacketBody
}
