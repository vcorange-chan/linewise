package dev.linewise.linewise_app

import android.content.Context
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.embedding.engine.dart.DartExecutor

/** A replaceable view of one process-owned Dart/Rust workspace. */
class MainActivity : FlutterActivity() {
    override fun provideFlutterEngine(context: Context): FlutterEngine {
        if (processOwner == null) {
            val appContext = context.applicationContext
            processOwner = ProcessEngineOwner { route, visible ->
                val engine = FlutterEngine(appContext)
                try {
                    installNativeMediaChannel(engine, appContext, visible)
                    engine.navigationChannel.setInitialRoute(route)
                    engine.dartExecutor.executeDartEntrypoint(DartExecutor.DartEntrypoint.createDefault())
                    engine
                } catch (error: Throwable) {
                    engine.destroy()
                    throw error
                }
            }
        }
        return checkNotNull(processOwner).engine(initialRoute ?: "/")
    }

    override fun shouldDestroyEngineWithHost(): Boolean = false
    override fun onResume() { super.onResume(); processOwner?.resumed(this) }
    override fun onPause() { processOwner?.detached(this); super.onPause() }
    override fun onDestroy() { processOwner?.detached(this); super.onDestroy() }

    companion object {
        // A process death discards this owner; SQLite handles that recovery.
        // Activity replacement keeps Dart's pending admissions and cleanup duty.
        private var processOwner: ProcessEngineOwner<FlutterEngine>? = null
    }
}
