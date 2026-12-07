// NotraSDK.kt — Drop-in Kotlin/Android/JVM wrapper built on libnotra_ffi via JNA.
// Bundle `libnotra_ffi.so` in `jniLibs/<abi>/` and include `net.java.dev.jna:jna` in Gradle.

package app.notra.sdk

import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer

interface NotraNativeLib : Library {
    fun notra_version(): String
    fun notra_open(dbPath: String, deviceId: String?): Pointer?
    fun notra_configure_neon(handle: Pointer, neonUrl: String?, mode: String?): Pointer?
    fun notra_dispatch_json(handle: Pointer, commandJson: String): Pointer?
    fun notra_free_string(ptr: Pointer?)
    fun notra_close(handle: Pointer)

    companion object {
        val INSTANCE: NotraNativeLib = Native.load("notra_ffi", NotraNativeLib::class.java)
    }
}

class NotraClient(dbPath: String, deviceId: String? = null) : AutoCloseable {
    private val lib = NotraNativeLib.INSTANCE
    private var handle: Pointer = lib.notra_open(dbPath, deviceId)
        ?: error("Failed to open Notra local SQLite database at $dbPath")

    fun version(): String = lib.notra_version()

    fun configureNeon(connectionString: String?, mode: String = "neon_http_sql"): String {
        val ptr = lib.notra_configure_neon(handle, connectionString, mode)
        return consumeCString(ptr)
    }

    fun dispatch(commandJson: String): String {
        val ptr = lib.notra_dispatch_json(handle, commandJson)
        return consumeCString(ptr)
    }

    fun syncNow(): String = dispatch("""{"cmd":"sync_now"}""")

    fun setOfflineMode(offline: Boolean): String =
        dispatch("""{"cmd":"set_offline_mode","args":{"offline":$offline}}""")

    private fun consumeCString(ptr: Pointer?): String {
        if (ptr == null) return """{"ok":false,"error":"null response"}"""
        return try {
            ptr.getString(0, "UTF-8")
        } finally {
            lib.notra_free_string(ptr)
        }
    }

    override fun close() {
        lib.notra_close(handle)
    }
}
