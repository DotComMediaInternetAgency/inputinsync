package com.inputinsync.app.data

import android.content.Context
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import com.inputinsync.app.net.HostAddress
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import org.json.JSONArray
import org.json.JSONObject

/** A computer this phone is paired with, and every address it has, best first. */
data class PairedHost(val name: String, val os: String, val addresses: List<HostAddress>, val encryptedKey: String)

/** How the remote looks, kept between launches. */
data class ViewSettings(
    val controlsHidden: Boolean = false,
    val directTouch: Boolean = false,
    val follow: Boolean = true,
    val dataSaver: Boolean = false,
    val fill: Boolean = false,
    val notification: Boolean = true,
)

private val Context.dataStore by preferencesDataStore("hosts")

/** Paired computers, one per name. */
class HostStore(private val context: Context, private val cipher: KeyCipher) {
    private val hostsKey = stringPreferencesKey("hosts")
    private val lastKey = stringPreferencesKey("last")

    val hosts: Flow<List<PairedHost>> = context.dataStore.data.map(::read).distinctUntilChanged()

    suspend fun find(name: String): PairedHost? = hosts.first().find { it.name == name }

    fun key(host: PairedHost): String? = cipher.decrypt(host.encryptedKey)

    suspend fun add(name: String, os: String, address: HostAddress, key: String) {
        val host = PairedHost(name, os, listOf(address), cipher.encrypt(key))
        update { hosts -> hosts.filterNot { it.name == name } + host }
    }

    /** Replaces what is known with the addresses the computer reported itself. */
    suspend fun setAddresses(name: String, addresses: List<HostAddress>) {
        if (addresses.isEmpty()) return
        update { hosts -> hosts.map { if (it.name == name) it.copy(addresses = addresses) else it } }
    }

    /** Remembers an address that was heard on the network. */
    suspend fun addAddress(name: String, address: HostAddress) {
        update { hosts ->
            hosts.map {
                if (it.name == name) it.copy(addresses = (listOf(address) + it.addresses).distinct()) else it
            }
        }
    }

    val view: Flow<ViewSettings> = context.dataStore.data.map { preferences ->
        val defaults = ViewSettings()
        ViewSettings(
            controlsHidden = preferences[CONTROLS_HIDDEN] ?: defaults.controlsHidden,
            directTouch = preferences[DIRECT_TOUCH] ?: defaults.directTouch,
            follow = preferences[FOLLOW] ?: defaults.follow,
            dataSaver = preferences[DATA_SAVER] ?: defaults.dataSaver,
            fill = preferences[FILL] ?: defaults.fill,
            notification = preferences[NOTIFICATION] ?: defaults.notification,
        )
    }.distinctUntilChanged()

    suspend fun setView(change: (ViewSettings) -> ViewSettings) {
        val current = view.first()
        val next = change(current)
        context.dataStore.edit {
            it[CONTROLS_HIDDEN] = next.controlsHidden
            it[DIRECT_TOUCH] = next.directTouch
            it[FOLLOW] = next.follow
            it[DATA_SAVER] = next.dataSaver
            it[FILL] = next.fill
            it[NOTIFICATION] = next.notification
        }
    }

    /** The computer to open when the app starts. */
    suspend fun lastUsed(): String? {
        val preferences = context.dataStore.data.first()
        return preferences[lastKey]?.takeIf { name -> read(preferences).any { it.name == name } }
    }

    suspend fun setLastUsed(name: String) {
        context.dataStore.edit { it[lastKey] = name }
    }

    suspend fun remove(name: String) {
        update { hosts -> hosts.filterNot { it.name == name } }
    }

    private suspend fun update(change: (List<PairedHost>) -> List<PairedHost>) {
        context.dataStore.edit { preferences ->
            val array = JSONArray()
            change(read(preferences)).forEach { host ->
                array.put(
                    JSONObject()
                        .put("name", host.name)
                        .put("os", host.os)
                        .put("addresses", JSONArray(host.addresses.map { it.toString() }))
                        .put("key", host.encryptedKey),
                )
            }
            preferences[hostsKey] = array.toString()
        }
    }

    private companion object {
        val CONTROLS_HIDDEN = booleanPreferencesKey("controls_hidden")
        val DIRECT_TOUCH = booleanPreferencesKey("direct_touch")
        val FOLLOW = booleanPreferencesKey("follow")
        val DATA_SAVER = booleanPreferencesKey("data_saver")
        val FILL = booleanPreferencesKey("fill")
        val NOTIFICATION = booleanPreferencesKey("notification")
    }

    private fun read(preferences: Preferences): List<PairedHost> = runCatching {
        val array = JSONArray(preferences[hostsKey] ?: "[]")
        List(array.length()) { index ->
            val host = array.getJSONObject(index)
            val addresses = host.getJSONArray("addresses")
            PairedHost(
                name = host.getString("name"),
                os = host.getString("os"),
                addresses = List(addresses.length()) { HostAddress.parse(addresses.getString(it)) }.filterNotNull(),
                encryptedKey = host.getString("key"),
            )
        }
    }.getOrDefault(emptyList())
}
