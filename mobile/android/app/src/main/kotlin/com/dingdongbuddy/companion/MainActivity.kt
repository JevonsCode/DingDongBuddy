package com.dingdongbuddy.companion

import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PowerManager
import android.provider.MediaStore
import android.provider.Settings
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.android.FlutterView
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors

/**
 * Hosts the Flutter UI and the few Android-only calls Dart cannot make
 * itself: QR scanning, Downloads, HyperOS settings shortcuts and launch links.
 */
class MainActivity : FlutterActivity() {
    private var channel: MethodChannel? = null
    private var pendingLaunchText: String? = null
    private val downloadCopies = Executors.newSingleThreadExecutor()

    override fun onDestroy() {
        downloadCopies.shutdown()
        super.onDestroy()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Flutter draws focus on the selected control. Android's extra
        // highlight on the host view outlines the entire app on key input.
        findViewById<FlutterView>(FLUTTER_VIEW_ID)?.setDefaultFocusHighlightEnabled(false)
        pendingLaunchText = launchText(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val text = launchText(intent) ?: return
        val current = channel
        if (current == null) {
            pendingLaunchText = text
        } else {
            current.invokeMethod("launchText", text)
        }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dingdong/native").apply {
            setMethodCallHandler(::handle)
        }
    }

    private fun handle(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "takeLaunchText" -> {
                result.success(pendingLaunchText)
                pendingLaunchText = null
            }
            "scanQr" -> scanQr(result)
            "deviceName" -> result.success(deviceName())
            "appVersion" -> result.success(packageManager.getPackageInfo(packageName, 0).versionName)
            "refreshNotificationChannels" -> {
                CompanionChannels.ensure(this)
                result.success(null)
            }
            "isXiaomi" -> result.success(
                Build.MANUFACTURER.equals("Xiaomi", true) ||
                    Build.BRAND.equals("Redmi", true) ||
                    Build.BRAND.equals("POCO", true),
            )
            "notificationsEnabled" -> result.success(
                getSystemService(NotificationManager::class.java).areNotificationsEnabled(),
            )
            "notificationChannels" -> result.success(CompanionChannels.states(this))
            "openChannelSettings" -> result.success(
                start(
                    Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                        .putExtra(Settings.EXTRA_APP_PACKAGE, packageName)
                        .putExtra(Settings.EXTRA_CHANNEL_ID, call.argument<String>("channel")),
                ),
            )
            "isIgnoringBatteryOptimizations" -> result.success(
                getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName),
            )
            "requestBatteryExemption" -> result.success(
                start(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName"))),
            )
            "openNotificationSettings" -> result.success(
                start(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName)),
            )
            "openAppDetails" -> result.success(openAppDetails())
            "openAutostart" -> result.success(
                start(
                    Intent().setComponent(
                        ComponentName(
                            "com.miui.securitycenter",
                            "com.miui.permcenter.autostart.AutoStartManagementActivity",
                        ),
                    ),
                ) || openAppDetails(),
            )
            "saveToDownloads" -> saveToDownloads(call, result)
            else -> result.notImplemented()
        }
    }

    // The PWA's "打开 DingDong App" button names this package in an intent
    // URI, which cannot carry the #pair= fragment in its data, so the full
    // link arrives as an extra.
    private fun launchText(intent: Intent?): String? = when (intent?.action) {
        Intent.ACTION_VIEW -> intent.getStringExtra(LINK_EXTRA) ?: intent.dataString
        Intent.ACTION_SEND -> intent.getStringExtra(Intent.EXTRA_TEXT)
        else -> null
    }?.takeIf { it.contains("#pair=") }

    private fun scanQr(result: MethodChannel.Result) {
        val options = GmsBarcodeScannerOptions.Builder()
            .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
            .build()
        GmsBarcodeScanning.getClient(this, options).startScan()
            .addOnSuccessListener { result.success(it.rawValue) }
            .addOnCanceledListener { result.success(null) }
            .addOnFailureListener { result.error("scan_failed", it.message, null) }
    }

    /** Keep the UI responsive while copying a file from the service cache. */
    private fun saveToDownloads(call: MethodCall, result: MethodChannel.Result) {
        val path = call.argument<String>("path")
        val name = call.argument<String>("name")
        val mime = call.argument<String>("mime") ?: "application/octet-stream"
        if (path == null || name == null) {
            result.error("bad_args", "path and name are required", null)
            return
        }
        downloadCopies.execute {
            try {
                val destination = copyDownload(File(path), name, mime)
                runOnUiThread { result.success(destination) }
            } catch (error: Exception) {
                runOnUiThread { result.error("save_failed", error.message, null) }
            }
        }
    }

    private fun copyDownload(source: File, name: String, mime: String): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            // On Android 8–9 no storage permission is needed in this directory.
            val directory = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
                ?: throw IllegalStateException("No external files directory")
            return savePrivateDownload(source, directory, name).path
        }
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, mime)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: throw IllegalStateException("MediaStore refused the download")
        try {
            val output = checkNotNull(contentResolver.openOutputStream(uri))
            output.use { target -> source.inputStream().use { it.copyTo(target) } }
            values.clear()
            values.put(MediaStore.Downloads.IS_PENDING, 0)
            check(contentResolver.update(uri, values, null, null) > 0)
        } catch (error: Exception) {
            runCatching { contentResolver.delete(uri, null, null) }
            throw error
        }
        // Android may have assigned a suffix to avoid overwriting an older file.
        val savedName = runCatching {
            val fields = arrayOf(MediaStore.Downloads.DISPLAY_NAME)
            contentResolver.query(uri, fields, null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            }
        }.getOrNull() ?: name
        return "${Environment.DIRECTORY_DOWNLOADS}/$savedName"
    }

    private fun deviceName(): String {
        val configured = Settings.Global.getString(contentResolver, "device_name")
        if (!configured.isNullOrBlank()) return configured.trim().take(32)
        val model = Build.MODEL.orEmpty()
        val manufacturer = Build.MANUFACTURER.orEmpty()
        val name = if (model.startsWith(manufacturer, ignoreCase = true)) model else "$manufacturer $model"
        return name.trim().ifEmpty {
            if (CompanionChannels.isEnglish(this)) "Android phone" else "Android 手机"
        }.take(32)
    }

    private fun openAppDetails(): Boolean =
        start(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))

    private fun start(intent: Intent): Boolean = try {
        startActivity(intent)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

    private companion object {
        const val LINK_EXTRA = "dingdong.link"
    }
}
