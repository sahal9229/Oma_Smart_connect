package com.omarchy.connect.net

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest

/**
 * Matches `crates/core/src/identity.rs` exactly so both desktop and phone
 * display the identical 6-digit SAS pairing verification code.
 */
object PairingIdentity {
    fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        return digest.joinToString("") { "%02x".format(it) }
    }

    fun computeSasCode(fpA: String, fpB: String): String {
        val a = fpA.lowercase()
        val b = fpB.lowercase()
        val (first, second) = if (a <= b) a to b else b to a

        val md = MessageDigest.getInstance("SHA-256")
        md.update("omarchy-connect-sas-v1\u0000".toByteArray(Charsets.UTF_8))
        md.update(first.toByteArray(Charsets.UTF_8))
        md.update(byteArrayOf(0))
        md.update(second.toByteArray(Charsets.UTF_8))
        val digest = md.digest()

        val value = ByteBuffer.wrap(digest, 0, 4)
            .order(ByteOrder.BIG_ENDIAN)
            .int
            .toLong() and 0xFFFF_FFFFL
        val sixDigit = value % 1_000_000L
        return "%06d".format(sixDigit)
    }
}
