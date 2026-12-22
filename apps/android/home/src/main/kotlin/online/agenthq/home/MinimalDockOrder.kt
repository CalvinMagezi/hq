package online.agenthq.home

import kotlin.math.roundToInt

/** Where the icon picked up at [from] would land after being dragged [dx] towards the end of the dock. */
internal fun dockTarget(from: Int, dx: Float, slot: Float, count: Int): Int =
    if (slot <= 0f || count <= 0) from else (from + (dx / slot).roundToInt()).coerceIn(0, count - 1)

/** How many slots a resting icon steps aside while the one at [from] hovers over [to]. */
internal fun dockShift(index: Int, from: Int, to: Int): Int = when {
    index > from && index <= to -> -1
    index < from && index >= to -> 1
    else -> 0
}

/** The icon under [x], counted from the start of the dock, or null when the press is in a gap or past the end. */
internal fun dockSlotAt(x: Float, slot: Float, icon: Float, count: Int): Int? {
    if (x < 0f || slot <= 0f) return null
    val index = (x / slot).toInt()
    return index.takeIf { it < count && x - it * slot <= icon }
}
