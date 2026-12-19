package online.agenthq.home

internal enum class IconStyle { System, Squircle, Themed, Hq }

private const val MONOCHROME_MIN_SDK = 33

internal fun tileFor(style: IconStyle, hasMonochrome: Boolean, sdkInt: Int): IconStyle = when (style) {
    IconStyle.System -> IconStyle.System
    IconStyle.Squircle -> IconStyle.Squircle
    IconStyle.Hq -> IconStyle.Hq
    IconStyle.Themed -> if (hasMonochrome && sdkInt >= MONOCHROME_MIN_SDK) IconStyle.Themed else IconStyle.Squircle
}
