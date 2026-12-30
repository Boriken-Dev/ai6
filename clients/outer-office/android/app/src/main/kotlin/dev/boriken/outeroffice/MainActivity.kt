package dev.boriken.outeroffice

import android.os.Bundle
import android.system.Os
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.security.KeyStore

class MainActivity : FlutterActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // An app has no HOME, and the keys of the person's own agents are kept under it.
        Os.setenv("HOME", filesDir.path, true)
        super.onCreate(savedInstanceState)
    }

    /** Android's trusted certificates in DER, the system's and those the person added. */
    private fun trustedCertificates(): List<ByteArray> {
        val store = KeyStore.getInstance("AndroidCAStore").apply { load(null) }
        return store.aliases().toList()
            .filter { it.startsWith("system:") || it.startsWith("user:") }
            .mapNotNull { alias ->
                try {
                    store.getCertificate(alias)?.encoded
                } catch (error: Exception) {
                    null
                }
            }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "outer_office/trust")
            .setMethodCallHandler { call, result ->
                if (call.method != "certificates") {
                    result.notImplemented()
                } else {
                    try {
                        result.success(trustedCertificates())
                    } catch (error: Exception) {
                        result.error("trust", error.javaClass.simpleName, null)
                    }
                }
            }
        val sealed = SealedValue(applicationContext)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "outer_office/keystore")
            .setMethodCallHandler { call, result ->
                try {
                    when (call.method) {
                        "read" -> result.success(sealed.read())
                        "write" -> {
                            sealed.write(call.arguments as String)
                            result.success(null)
                        }
                        "delete" -> {
                            sealed.delete()
                            result.success(null)
                        }
                        else -> result.notImplemented()
                    }
                } catch (error: Exception) {
                    // The class only: a message could quote what was being sealed.
                    result.error("keystore", error.javaClass.simpleName, null)
                }
            }
    }
}
