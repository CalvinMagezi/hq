package example.hq.spike.bridge

import android.app.usage.NetworkStats
import android.app.usage.NetworkStatsManager
import android.content.Context
import android.net.ConnectivityManager
import android.os.Build
import android.os.Process
import example.hq.spike.download.AndroidDownloadEnv
import java.time.LocalDate
import java.time.ZoneId

/**
 * Android's own history of what this app moved over mobile data and Wi-Fi, for [DeviceFactsWatch]. The hub runs as this app, so
 * its calls are counted too, and traffic between the app and the hub on the phone is not. An app may read its own history with no
 * permission. Android 10 and newer: before it, mobile data cannot be asked for without the SIM's identity.
 */
object DeviceDataUse {
    fun read(context: Context, nowMs: Long): DeviceFactsRules.DataUse? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return null
        return runCatching {
            val stats = context.getSystemService(NetworkStatsManager::class.java)
            val zone = ZoneId.systemDefault()
            val today = LocalDate.now(zone)
            fun startOf(day: LocalDate) = day.atStartOfDay(zone).toInstant().toEpochMilli()
            val dayStart = startOf(today)
            val weekStart = startOf(today.minusDays(6))
            val monthStart = startOf(today.withDayOfMonth(1))
            val from = minOf(weekStart, monthStart)
            @Suppress("DEPRECATION")
            val mobile = buckets(stats.queryDetailsForUid(ConnectivityManager.TYPE_MOBILE, null, from, nowMs, Process.myUid()))
            @Suppress("DEPRECATION")
            val wifi = buckets(stats.queryDetailsForUid(ConnectivityManager.TYPE_WIFI, null, from, nowMs, Process.myUid()))
            // Kept apart by the tag the download puts on its connections (AndroidDownloadEnv).
            fun tagged(type: Int) = buckets(stats.queryDetailsForUidTag(type, null, from, nowMs, Process.myUid(), AndroidDownloadEnv.UPDATES_TAG))
            @Suppress("DEPRECATION")
            val updates = runCatching { tagged(ConnectivityManager.TYPE_MOBILE) to tagged(ConnectivityManager.TYPE_WIFI) }.getOrNull()
            DeviceFactsRules.dataUse(nowMs / 1000, mobile, wifi, dayStart, weekStart, monthStart, updates)
        }.getOrNull()
    }

    private fun buckets(stats: NetworkStats): List<DeviceFactsRules.Bucket> = stats.use {
        val out = mutableListOf<DeviceFactsRules.Bucket>()
        val bucket = NetworkStats.Bucket()
        while (it.hasNextBucket()) {
            it.getNextBucket(bucket)
            out += DeviceFactsRules.Bucket(bucket.startTimeStamp, bucket.endTimeStamp, bucket.rxBytes + bucket.txBytes)
        }
        out
    }
}
