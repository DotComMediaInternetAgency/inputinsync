package com.inputinsync.app.protocol

import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/** The HMAC handshake of `crates/inputinsync-core/src/auth.rs`. */
object Auth {
    private val CLIENT = "inputinsync-client".toByteArray()
    private val SERVER = "inputinsync-server".toByteArray()

    private fun mac(key: String, role: ByteArray, serverNonce: ByteArray, clientNonce: ByteArray): ByteArray =
        Mac.getInstance("HmacSHA256").run {
            init(SecretKeySpec(key.toByteArray(), "HmacSHA256"))
            update(role)
            update(serverNonce)
            doFinal(clientNonce)
        }

    fun clientProof(key: String, serverNonce: ByteArray, clientNonce: ByteArray): ByteArray =
        mac(key, CLIENT, serverNonce, clientNonce)

    /** Whether the computer showed that it holds the same key. */
    fun verifyServer(key: String, serverNonce: ByteArray, clientNonce: ByteArray, proof: ByteArray): Boolean =
        MessageDigest.isEqual(mac(key, SERVER, serverNonce, clientNonce), proof)
}
