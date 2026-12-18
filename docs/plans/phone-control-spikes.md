# Phone control spikes (T0): run on the A32, record pass or fail

These answer questions the control threads depend on. They need the real phone (Galaxy A32 SM-A325F, Android 13, One UI 5.1)
plugged into the Mac by USB, with USB debugging accepted once. A cloud session cannot run them. S2 and S4 gate T2 and T6: they
decide whether the Mac can set the listener up alone or the owner must do one guided step.

Package names below: app `online.agenthq.app`, launcher `online.agenthq.home`. Replace if you built with `-Phq.appId`.
Record each result in the table at the bottom, with the date and the One UI build (`adb shell getprop ro.build.display.id`).

## Before you start
```
adb devices            # one device, state "device" (not "unauthorized")
adb shell getprop ro.build.version.release
adb shell pm list packages online.agenthq
```

## S1: live wallpaper on the lock screen
Set a non-Samsung live wallpaper (any, from Settings, Wallpaper and style). Lock the screen and wake it: does it animate on the lock
screen? Reboot with `adb reboot`, unlock: is it still set? Pass means animated on the lock screen and survives reboot.

## S2: which adb grants stick across a reboot
For each, run the grant, check it, `adb reboot`, wait for boot, check again. List the ones that need redoing.
```
adb shell pm grant online.agenthq.app android.permission.WRITE_SECURE_SETTINGS
adb shell dumpsys package online.agenthq.app | grep -E "WRITE_SECURE_SETTINGS|granted"
adb shell cmd notification allow_listener online.agenthq.app/<listener component, once T2 has one>
adb shell cmd notification list_listeners 2>/dev/null | head
adb shell appops set online.agenthq.app GET_USAGE_STATS allow
adb shell appops get online.agenthq.app GET_USAGE_STATS
adb shell dpm set-active-admin online.agenthq.app/<admin component, once T4 has one>
```
Wireless debugging is expected NOT to survive reboot; confirm and note it. USB debugging should.

## S4: can adb enable a listener on a sideloaded APK on Android 13?
Android 13 blocks accessibility and notification-listener access for sideloaded apps ("restricted settings") until the owner allows it
in App info, three dots, Allow restricted settings. With the debug APK installed by `adb install` (not the Play Store):
```
adb shell cmd notification allow_listener online.agenthq.app/<listener component>
adb shell cmd notification list_listeners
```
Pass means the listener is enabled without the manual step. If it fails, record the exact message. Then try the manual step and note
how many taps it takes, so the guided screen in T2 can be written for it.

## S5: Samsung always-on display
Settings, Lock screen, Always On Display. Does it accept a custom image from a third-party app through any supported route, or only
from Samsung's own settings? Record what the Settings screen offers; do not root or patch anything.

## S6: cost of LauncherApps, UsageStatsManager and a listener running together
With the launcher and the T2 listener installed and T5's usage access granted, leave the phone unplugged for one hour, screen mostly
off, then:
```
adb shell dumpsys batterystats --reset        # before the hour
adb shell dumpsys batterystats online.agenthq.app | head -60
adb shell dumpsys meminfo online.agenthq.app | head -30
adb shell dumpsys meminfo online.agenthq.home | head -30
```
Record battery percent used by each package and total PSS. Compare with the app alone (the same hour with the launcher and listener off).

## S7: lockNow() through a device admin on One UI 5.1
Needs T4's admin component. Activate it from the prompt, call lock now, check the screen locks. Then revoke: Settings, Security and
privacy, More security settings, Device admin apps. Record where revoking lives and whether the app can be uninstalled while active.

## Results
| Spike | Date | Pass or fail | One UI build | Notes |
|---|---|---|---|---|
| S1 | | | | |
| S2 | | | | |
| S4 | | | | |
| S5 | | | | |
| S6 | | | | |
| S7 | | | | |
