package example.hq.spike.ui.usage

// A release build carries no design data; the debug source set holds the real one.
@Suppress("UNUSED_PARAMETER")
fun balanceFixture(name: String?): BalanceChip? = null

@Suppress("UNUSED_PARAMETER")
fun lineFixture(name: String?): UsageLine? = null

@Suppress("UNUSED_PARAMETER")
fun snapshotFixture(name: String?, nowSeconds: Long = 0): UsageSnapshot? = null
