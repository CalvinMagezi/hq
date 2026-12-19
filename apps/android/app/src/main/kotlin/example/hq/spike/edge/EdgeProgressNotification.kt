package example.hq.spike.edge

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.annotation.RequiresApi
import androidx.compose.ui.graphics.toArgb
import androidx.core.app.NotificationCompat
import androidx.core.app.RemoteInput as CompatRemoteInput
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.R
import example.hq.spike.ShellActivity
import example.hq.spike.data.ChatEvent
import example.hq.spike.ui.shell.Links
import example.hq.spike.ui.theme.Mts

/** Pure specification of one API 36 `Notification.ProgressStyle` segment (5 stages: Clone -> Edit -> PR -> CI -> Review). */
data class ProgressSegmentSpec(
    val id: Int,
    val length: Int,
    val color: Int,
)

/** Pure specification of the API 36 `Notification.ProgressStyle` Live Update payload. */
data class ProgressStyleSpec(
    val progress: Int,
    val shortCriticalText: String,
    val ongoing: Boolean,
    val segments: List<ProgressSegmentSpec>,
)

/**
 * Pure presentation model for an `hq-edge` live progress notification.
 *
 * Maps the 5-stage pipeline (`Clone -> Edit -> PR -> CI -> Review`) cleanly for both
 * Android 16+ `Notification.ProgressStyle` Live Updates and Android 12–15 `NotificationCompat`
 * fallback notifications.
 */
data class EdgeNotificationModel(
    val sessionId: String,
    val phase: String,
    val stageIndex: Int,
    val progress: Int,
    val ongoing: Boolean,
    val terminal: Boolean,
    val networkPaused: Boolean,
    val holdWakeLock: Boolean,
    val cpuIdlePhase: Boolean,
    val title: String,
    val phaseLabel: String,
    val shortStatus: String,
    val body: String,
    val filesTouchedCount: Int,
    val elapsedText: String,
    val startedAtMs: Long,
    val accentColor: Int,
    val reviewDiffLink: String,
    val openChatLink: String,
    val showQuickActions: Boolean,
    val showCompletionActions: Boolean,
)

/**
 * Maps `hq-edge` daemon progress events into Android notifications.
 *
 * - API 36+ (Android 16): `Notification.ProgressStyle` Live Updates across 5 segments
 *   (`Clone -> Edit -> PR -> CI -> Review`).
 * - API 31–35 (Android 12–15, e.g. Samsung A32 Android 13): ongoing `NotificationCompat`
 *   progress notification showing current phase, files touched, and elapsed time.
 * - Mid-flight actions: inline `RemoteInput` text reply (`Steer`) + `Stop`.
 * - Completion actions: `Review Diff` + `Open Chat` (never auto-merge from lock screen).
 */
object EdgeProgressNotification {
    private const val ID_BASE = 220_000
    private const val ID_SPAN = 10_000
    private const val MAX_PROGRESS = 100
    private const val SEGMENT_LEN = 20
    private const val SEGMENT_COUNT = 5
    private const val SDK_AUTH_ACTION = 31

    private val COLOR_BRAND = Mts.BrandBlue.toArgb()
    private val COLOR_GREEN = Mts.BrandGreen.toArgb()
    private val COLOR_AMBER = Mts.Amber.toArgb()
    private val COLOR_RED = Mts.Danger.toArgb()
    private val COLOR_TRACK = Mts.Line.toArgb()

    /** Carries the session id on a posted progress notification, so a reconnect can check it. */
    const val EXTRA_SESSION = "edge_session_id"
    /** `Notification.EXTRA_REQUEST_PROMOTED_ONGOING`, named here because compileSdk 36.0 lacks it. */
    private const val EXTRA_PROMOTED = "android.requestPromotedOngoing"

    fun notificationId(sessionId: String): Int = ID_BASE + Math.abs(sessionId.hashCode() % ID_SPAN)

    /** A separate id for the short "sent" note, so it never replaces the progress notification. */
    fun feedbackId(sessionId: String): Int = notificationId(sessionId) + ID_SPAN

    /** Formats elapsed duration compactly (`12s`, `3m 05s`, `1h 02m`). */
    fun formatElapsed(context: Context, elapsedMs: Long): String {
        val totalSec = (elapsedMs / 1000L).coerceAtLeast(0L)
        val hours = totalSec / 3600L
        val mins = (totalSec % 3600L) / 60L
        val secs = totalSec % 60L
        return when {
            hours > 0L -> context.getString(R.string.edge_elapsed_hours, hours.toString(), "%02d".format(mins))
            mins > 0L -> context.getString(R.string.edge_elapsed_minutes, mins.toString(), "%02d".format(secs))
            else -> context.getString(R.string.edge_elapsed_seconds, secs.toString())
        }
    }

    /** Nothing runs after these. [GONE] stands for a session HQ no longer knows. */
    fun isTerminalPhase(phase: String): Boolean =
        phase == "ready_for_review" || phase == "blocked" || phase == "handed_over" || phase == "stopped" || phase == GONE

    const val GONE = "gone"

    /** Power discipline: never hold a wake lock during `waiting_ci` or terminal phases. */
    fun isCpuIdlePhase(phase: String): Boolean =
        phase == "waiting_ci" || isTerminalPhase(phase)

    fun mapState(
        context: Context,
        event: ChatEvent.EdgeProgress,
        nowMs: Long = System.currentTimeMillis(),
    ): EdgeNotificationModel {
        val startedAtMs = if (event.startedAtSec > 0L) event.startedAtSec * 1000L else nowMs
        val elapsedText = formatElapsed(context, (nowMs - startedAtMs).coerceAtLeast(0L))
        val (stageIndex, progress, terminal, baseLabelRes, shortRes, accent) = when (event.phase) {
            "cloning" -> PhaseSpec(0, 10, false, R.string.edge_phase_cloning, R.string.edge_short_clone, COLOR_BRAND)
            "editing" -> PhaseSpec(1, 30, false, R.string.edge_phase_editing, R.string.edge_short_edit, COLOR_BRAND)
            "publishing" -> PhaseSpec(2, 50, false, R.string.edge_phase_publishing, R.string.edge_short_pr, COLOR_BRAND)
            "waiting_ci" -> PhaseSpec(3, 70, false, R.string.edge_phase_waiting_ci, R.string.edge_short_ci, COLOR_BRAND)
            "diagnosing_ci" -> PhaseSpec(3, 75, false, R.string.edge_phase_diagnosing_ci, R.string.edge_short_ci, COLOR_AMBER)
            "fixing_ci" -> PhaseSpec(3, 80, false, R.string.edge_phase_fixing_ci, R.string.edge_short_fix_ci, COLOR_AMBER)
            "ready_for_review" -> PhaseSpec(4, 100, true, R.string.edge_phase_ready_for_review, R.string.edge_short_review, COLOR_GREEN)
            "handed_over" -> PhaseSpec(4, 100, true, R.string.edge_phase_handed_over, R.string.edge_short_handed, COLOR_TRACK)
            "stopped" -> PhaseSpec(3, 100, true, R.string.edge_phase_stopped, R.string.edge_short_stopped, COLOR_TRACK)
            else -> PhaseSpec(3, 100, true, R.string.edge_phase_blocked, R.string.edge_short_blocked, COLOR_RED)
        }
        val ongoing = !terminal
        val paused = ongoing && event.networkPaused
        val phaseLabel = if (paused) context.getString(R.string.edge_phase_paused_offline) else context.getString(baseLabelRes)
        val title = listOf(event.repo, event.branch).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { event.sessionId }

        val parts = mutableListOf(phaseLabel)
        if (event.filesTouchedCount > 0) {
            parts += context.resources.getQuantityString(R.plurals.edge_diff_files_count, event.filesTouchedCount, event.filesTouchedCount.toString())
        }
        parts += elapsedText
        val body = if (event.phase == "blocked" && !event.blockedReason.isNullOrBlank()) {
            "$phaseLabel · ${event.blockedReason}"
        } else {
            parts.joinToString(" · ")
        }

        val reviewDiffLink = "hq://helpers/${event.sessionId}?diff=1"
        val openChatLink = event.ownerThread?.takeIf { it.isNotBlank() }?.let { "hq://chat/$it" } ?: "hq://chat"

        return EdgeNotificationModel(
            sessionId = event.sessionId,
            phase = event.phase,
            stageIndex = stageIndex,
            progress = progress,
            ongoing = ongoing,
            terminal = terminal,
            networkPaused = paused,
            holdWakeLock = false,
            cpuIdlePhase = isCpuIdlePhase(event.phase),
            title = title,
            phaseLabel = phaseLabel,
            shortStatus = context.getString(if (paused) R.string.edge_short_offline else shortRes),
            body = body,
            filesTouchedCount = event.filesTouchedCount,
            elapsedText = elapsedText,
            startedAtMs = startedAtMs,
            accentColor = if (paused) COLOR_AMBER else accent,
            reviewDiffLink = reviewDiffLink,
            openChatLink = openChatLink,
            showQuickActions = ongoing,
            showCompletionActions = terminal,
        )
    }

    /** Posts or updates the live progress notification for [event]. */
    fun notify(context: Context, event: ChatEvent.EdgeProgress, nowMs: Long = System.currentTimeMillis()) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        nm.notify(notificationId(event.sessionId), build(context, event, nowMs))
    }

    /** Cancels the progress notification for [sessionId]. */
    fun cancel(context: Context, sessionId: String) {
        context.getSystemService(NotificationManager::class.java)?.cancel(notificationId(sessionId))
    }

    /** True when the platform supports Android 16+ `Notification.ProgressStyle` Live Updates. */
    fun usesProgressStyle(sdkInt: Int = Build.VERSION.SDK_INT): Boolean = sdkInt >= 36

    /** Builds the 5-segment API 36 `Notification.ProgressStyle` specification from [model]. */
    fun progressStyleSpec(model: EdgeNotificationModel): ProgressStyleSpec {
        val segments = (0 until SEGMENT_COUNT).map { i ->
            val segColor = when {
                i < model.stageIndex -> COLOR_GREEN
                i == model.stageIndex -> model.accentColor
                else -> COLOR_TRACK
            }
            ProgressSegmentSpec(id = i, length = SEGMENT_LEN, color = segColor)
        }
        return ProgressStyleSpec(
            progress = model.progress,
            shortCriticalText = model.shortStatus,
            ongoing = model.ongoing,
            segments = segments,
        )
    }

    /** Builds the platform-appropriate notification (API 36 `ProgressStyle`, API 31–35 `NotificationCompat`). */
    fun build(
        context: Context,
        event: ChatEvent.EdgeProgress,
        nowMs: Long = System.currentTimeMillis(),
        sdkInt: Int = Build.VERSION.SDK_INT,
    ): Notification {
        val model = mapState(context, event, nowMs)
        return if (usesProgressStyle(sdkInt) && Build.VERSION.SDK_INT >= 36) {
            buildApi36(context, model)
        } else {
            buildCompat(context, model)
        }
    }

    @RequiresApi(36)
    private fun buildApi36(context: Context, model: EdgeNotificationModel): Notification {
        val spec = progressStyleSpec(model)
        val style = Notification.ProgressStyle()
            .setProgress(spec.progress)
            .setStyledByProgress(true)
        spec.segments.forEach { seg ->
            style.addProgressSegment(Notification.ProgressStyle.Segment(seg.length).setId(seg.id).setColor(seg.color))
        }

        val iconRes = HubService.statIcon(context)
        val icon = Icon.createWithResource(context, iconRes)
        val tap = openLink(context, if (model.terminal) model.reviewDiffLink else "hq://helpers/${model.sessionId}")
        val builder = Notification.Builder(context, AlertPoster.EDGE_PROGRESS)
            .setSmallIcon(iconRes)
            .setContentTitle(model.title)
            .setContentText(model.body)
            .setSubText(model.phaseLabel)
            .setShortCriticalText(model.shortStatus)
            .setStyle(style)
            .setOngoing(model.ongoing)
            .setAutoCancel(model.terminal)
            .setOnlyAlertOnce(model.ongoing)
            .setWhen(model.startedAtMs)
            .setShowWhen(true)
            .setUsesChronometer(model.ongoing && !model.networkPaused)
            .setCategory(Notification.CATEGORY_PROGRESS)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(AlertPoster.publicVersion(context, AlertPoster.EDGE_PROGRESS))
            .setContentIntent(tap)
            .addExtras(Bundle().apply {
                putString(EXTRA_SESSION, model.sessionId)
                putBoolean(EXTRA_PROMOTED, model.ongoing)
            })

        if (model.showQuickActions) {
            val remoteInput = RemoteInput.Builder(EdgeActionReceiver.KEY_STEER_TEXT)
                .setLabel(context.getString(R.string.edge_action_steer_hint))
                .build()
            val steerAction = Notification.Action.Builder(
                icon,
                context.getString(R.string.edge_action_steer),
                EdgeActionReceiver.steerIntent(context, model.sessionId),
            ).addRemoteInput(remoteInput).setAuthenticationRequired(true).build()
            val stopAction = Notification.Action.Builder(
                icon,
                context.getString(R.string.edge_action_stop),
                EdgeActionReceiver.stopIntent(context, model.sessionId),
            ).setAuthenticationRequired(true).build()
            builder.addAction(steerAction)
            builder.addAction(stopAction)
        } else if (model.showCompletionActions) {
            builder.addAction(
                Notification.Action.Builder(
                    icon,
                    context.getString(R.string.edge_action_review_diff),
                    openLink(context, model.reviewDiffLink),
                ).build(),
            )
            builder.addAction(
                Notification.Action.Builder(
                    icon,
                    context.getString(R.string.edge_action_open_chat),
                    openLink(context, model.openChatLink),
                ).build(),
            )
        }
        return builder.build()
    }

    private fun buildCompat(context: Context, model: EdgeNotificationModel): Notification {
        val iconRes = HubService.statIcon(context)
        val tap = openLink(context, if (model.terminal) model.reviewDiffLink else "hq://helpers/${model.sessionId}")
        val builder = NotificationCompat.Builder(context, AlertPoster.EDGE_PROGRESS)
            .setSmallIcon(iconRes)
            .setContentTitle(model.title)
            .setContentText(model.body)
            .setSubText(model.phaseLabel)
            .setOngoing(model.ongoing)
            .setAutoCancel(model.terminal)
            .setOnlyAlertOnce(model.ongoing)
            .setWhen(model.startedAtMs)
            .setShowWhen(true)
            .setUsesChronometer(model.ongoing && !model.networkPaused)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(AlertPoster.publicVersion(context, AlertPoster.EDGE_PROGRESS))
            .setContentIntent(tap)
            .setColor(model.accentColor)
            .addExtras(Bundle().apply { putString(EXTRA_SESSION, model.sessionId) })

        if (model.ongoing) {
            builder.setProgress(MAX_PROGRESS, model.progress, false)
        } else {
            builder.setProgress(0, 0, false)
        }

        if (model.showQuickActions) {
            val remoteInput = CompatRemoteInput.Builder(EdgeActionReceiver.KEY_STEER_TEXT)
                .setLabel(context.getString(R.string.edge_action_steer_hint))
                .build()
            val steerBuilder = NotificationCompat.Action.Builder(
                iconRes,
                context.getString(R.string.edge_action_steer),
                EdgeActionReceiver.steerIntent(context, model.sessionId),
            ).addRemoteInput(remoteInput)
            val stopBuilder = NotificationCompat.Action.Builder(
                iconRes,
                context.getString(R.string.edge_action_stop),
                EdgeActionReceiver.stopIntent(context, model.sessionId),
            )
            if (Build.VERSION.SDK_INT >= SDK_AUTH_ACTION) {
                steerBuilder.setAuthenticationRequired(true)
                stopBuilder.setAuthenticationRequired(true)
            }
            builder.addAction(steerBuilder.build())
            builder.addAction(stopBuilder.build())
        } else if (model.showCompletionActions) {
            builder.addAction(
                NotificationCompat.Action.Builder(
                    iconRes,
                    context.getString(R.string.edge_action_review_diff),
                    openLink(context, model.reviewDiffLink),
                ).build(),
            )
            builder.addAction(
                NotificationCompat.Action.Builder(
                    iconRes,
                    context.getString(R.string.edge_action_open_chat),
                    openLink(context, model.openChatLink),
                ).build(),
            )
        }
        return builder.build()
    }

    private fun openLink(context: Context, link: String): PendingIntent {
        val intent = Intent(context, ShellActivity::class.java)
            .setData(Uri.parse(link))
            .putExtra(Links.EXTRA, link)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        return PendingIntent.getActivity(
            context,
            link.hashCode(),
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }

    private data class PhaseSpec(
        val stageIndex: Int,
        val progress: Int,
        val terminal: Boolean,
        val labelRes: Int,
        val shortRes: Int,
        val accent: Int,
    )
}
