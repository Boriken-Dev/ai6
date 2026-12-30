package dev.boriken.outeroffice

import android.os.Bundle
import android.system.Os
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // An app has no HOME, and the keys of the person's own agents are kept under it.
        Os.setenv("HOME", filesDir.path, true)
        super.onCreate(savedInstanceState)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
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
