# Work wake lock: what the code does and the unplugged Doze test (WA8)

Code: `apps/android/app/src/main/kotlin/example/hq/spike/WorkWake.kt`, started from `HubService`. The
decisions are `WorkWakeRules` and are unit tested (`WorkWakeTest`); the device test below is not run yet.

## What it does

- While at least one helper HQ can reach is running, or an edge session is in a phase other than
  `waiting_ci` or ended, the hub holds one `PARTIAL_WAKE_LOCK` named `hq:work-wake`.
- It is taken with a 6 minute timeout and taken again every 3 minutes while work goes on, so a process
  that dies cannot hold the phone awake past 6 minutes.
- One unbroken stretch is capped at 6 hours. Past it the lock is let go and stays off until the
  helper list has been empty and new work starts, so a helper stuck on "running" cannot drain the phone.
- With no work nothing runs: the loop waits for a `helpers:change` or `session:changed` frame, or an edge
  progress change, with a 10 minute ceiling for a missed frame. Looks are at least 10 seconds apart.
- The foreground service type (`specialUse`) was already declared in the manifest, and `WAKE_LOCK` too.

Not part of this change: parking charter jobs for the whole away period instead of 60 seconds (the
server side of WA8, with walk-away mode), and any screen line that says the lock is held.

## The A32 check (about 70 minutes)

Install the build, then:

1. **Lock holds only with work.** Start no helper. `adb shell dumpsys power | grep hq:work-wake` shows
   nothing. Start a helper from chat. Within about 15 seconds the line appears (`PARTIAL_WAKE_LOCK
   'hq:work-wake'`). Stop the helper (or let it finish): the line is gone within about 15 seconds.
2. **Edge session.** Start a repo edit. The lock is held in `cloning`, `editing`, `publishing` and the
   CI fix phases, and is not held in `waiting_ci`.
3. **Cap and lease.** Not worth waiting 6 hours: force-stop the app while a helper runs and confirm
   `hq:work-wake` disappears within 6 minutes.
4. **The hour test.** Unplugged, screen off, a helper running a real task on the Mac, started from the
   phone, with a question it has to ask the phone after about 40 minutes.
   - Before: `adb shell dumpsys batterystats --reset`, note the battery percent and the time.
   - After 60 minutes: note the percent; `adb shell dumpsys batterystats | grep -A3 hq:work-wake`
     for the held time; `adb shell dumpsys deviceidle` to see whether the phone was in Doze.
   - Pass: the helper's question reached the phone as a notice within 2 minutes of being asked, the lock
     was held for the whole hour, and the drain is below 8 percent for the hour. Record the numbers
     here (date, build, percent, held time, notice delay).
5. **The same hour with no helper** (the T1 idle number): the lock must not appear and the drain should
   match the idle figure from `idle-cost-t1`.

If the drain is above 8 percent with the lock held, try the same hour with the lock off first (a build
without `WorkWake`) before blaming it: the radio and the chat socket cost most of it.

## Results

Not run yet.
