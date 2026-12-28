package com.dingdongbuddy.companion

import android.app.NotificationChannel
import android.app.NotificationChannelGroup
import android.app.NotificationManager
import android.content.ContentResolver
import android.content.Context
import android.media.AudioAttributes
import android.net.Uri
import android.os.Build
import java.io.File

/**
 * Android notification channels, one per reminder kind, created natively so
 * their sounds are frozen as name-based URIs (verified in the Kotlin
 * prototype). Dart posts to these ids through flutter_local_notifications.
 *
 * Channel sound and vibration cannot change after creation: to ship new
 * defaults, add a new id and move the old one to [retiredChannels].
 */
object CompanionChannels {
    const val COMPLETION = "agent_completion_v2"
    const val ATTENTION = "agent_attention_v2"
    const val CONNECTION = "relay_connection_v1"
    const val LATE = "agent_late_v1"
    private const val GROUP_AGENT = "agent"
    private val retiredChannels = listOf("agent_completion_v1", "agent_attention_v1")

    // Shared with LanguagePreference. Names can be updated in place while
    // channel ids and all user-controlled notification options stay intact.
    fun isEnglish(context: Context): Boolean = runCatching {
        val pref = File(context.filesDir, "dingdong-language")
        pref.length() == 2L && pref.readText() == "en"
    }.getOrDefault(false)

    fun ensure(context: Context) {
        val en = isEnglish(context)
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannelGroup(
            NotificationChannelGroup(GROUP_AGENT, if (en) "AI alerts" else "Agent 提醒"),
        )
        val audio = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_NOTIFICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        val completion = NotificationChannel(
            COMPLETION,
            if (en) "Task completed" else "Agent 完成",
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = if (en) "Get an alert when an agent finishes a task." else "Agent 完成一轮任务时提醒。"
            group = GROUP_AGENT
            setSound(rawUri(context, "agent_completion"), audio)
            enableVibration(true)
            vibrationPattern = longArrayOf(0, 120, 80, 120)
            setShowBadge(true)
        }
        val attention = NotificationChannel(
            ATTENTION,
            if (en) "Action required" else "Agent 需要你处理",
            NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = if (en) "An agent is waiting for approval or an answer." else "Agent 等待你确认、授权或回答问题时提醒。"
            group = GROUP_AGENT
            setSound(rawUri(context, "agent_attention"), audio)
            enableVibration(true)
            vibrationPattern = longArrayOf(0, 300, 150, 300, 150, 600)
            enableLights(true)
            setShowBadge(true)
        }
        val connection = NotificationChannel(
            CONNECTION,
            if (en) "Connection status" else "连接状态",
            NotificationManager.IMPORTANCE_MIN,
        ).apply {
            description = if (en) "Keep an encrypted connection for timely AI alerts." else "保持与电脑的加密连接，用于及时收到 Agent 提醒。"
            setShowBadge(false)
            setSound(null, null)
        }
        // Reminders that arrive long after they were sent, or that were
        // missed while offline: shown, but without ringing hours later.
        val late = NotificationChannel(
            LATE,
            if (en) "Delayed alerts" else "延迟送达的提醒",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = if (en) "Receive missed alerts silently after reconnecting." else "离线或被系统暂停期间错过、恢复连接后补发的 Agent 提醒，不响铃。"
            group = GROUP_AGENT
            setSound(null, null)
            enableVibration(false)
            setShowBadge(true)
        }
        manager.createNotificationChannels(listOf(completion, attention, connection, late))
        retiredChannels.forEach(manager::deleteNotificationChannel)
    }

    /** Importance of each Agent channel; NONE means the user blocked it. */
    fun states(context: Context): Map<String, Any> {
        val manager = context.getSystemService(NotificationManager::class.java)
        fun state(id: String): Map<String, Any> {
            val channel = manager.getNotificationChannel(id)
            val groupBlocked = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P &&
                channel?.group?.let { manager.getNotificationChannelGroup(it)?.isBlocked } == true
            return mapOf(
                "exists" to (channel != null),
                "importance" to (channel?.importance ?: NotificationManager.IMPORTANCE_NONE),
                "blocked" to (channel == null || groupBlocked ||
                    channel.importance == NotificationManager.IMPORTANCE_NONE),
                "sound" to (channel?.sound != null),
            )
        }
        return mapOf(
            "appEnabled" to manager.areNotificationsEnabled(),
            COMPLETION to state(COMPLETION),
            ATTENTION to state(ATTENTION),
            LATE to state(LATE),
        )
    }

    // Name-based, not R.raw ids: the channel stores this URI forever, and
    // numeric resource ids can change between builds.
    private fun rawUri(context: Context, name: String): Uri =
        Uri.parse("${ContentResolver.SCHEME_ANDROID_RESOURCE}://${context.packageName}/raw/$name")
}
