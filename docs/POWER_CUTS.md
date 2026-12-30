---
audience: owner
order: 16
summary: "Keep the computers at home reachable through a power cut, using a phone's mobile data."
updated: 2026-12-27
---

# Staying online through a power cut

When the power goes, the router goes with it, and the computers at home lose the internet while they still
have battery. A phone that stays at home, with a SIM that has data, can cover the gap: HQ on that phone turns
its hotspot on when home Wi-Fi goes, and off when Wi-Fi is back.

## Set up the phone, once

It needs Android 11 to 15. From Android 16 only the phone itself may start a hotspot, so HQ does not offer
the switch there.

1. Connect the phone to your home Wi-Fi.
2. In AgentHQ, open **Permissions and privacy**, find **Power cuts** and turn on **Hotspot when home Wi-Fi
   goes**. This saves the Wi-Fi you are on as home.
3. Tap **Open that switch** and turn on **Modify system settings** for AgentHQ.
4. Tap **Try the hotspot now**. It turns the hotspot on for a few seconds and off again. If it says the phone
   did not let HQ do it, the feature will not work on this phone: tell HQ, and turn the hotspot on by hand
   when the power goes.
5. In Android's hotspot settings, turn **Wi-Fi sharing** on if the phone has it, so it can see home Wi-Fi
   come back while the hotspot runs. Turn off the timer that switches the hotspot off when nothing is
   connected.
6. Let AgentHQ run in the background ([When HQ stops in the background](KEEP_RUNNING.md)).

## Ask HQ for it from away

With the phone at home paired to the phone that holds your HQ, you can tell HQ "turn on the hotspot on the
home phone", "turn it off" or "how is the hotspot". Turning it on or off shows you one card to approve.
Only your own chat can ask: helpers and connected apps cannot.

On the phone at home, open **Pair a device** and, under the phone that holds your HQ, tap **Let it switch
the hotspot on this phone**. It needs **Modify system settings** (step 3 above), but not the automatic
switch.

- Asked for while home Wi-Fi is up, the hotspot stays for two hours, then follows the rules below again.
- Turning it on works after **Turn off** and after the 3 GB stop, which starts a new 3 GB. A battery at 15%
  still refuses.
- With the automatic switch off, a hotspot you asked for stays on until you ask for it to go, and no data or
  battery stop applies.
- The phone needs signal. If Android turns Wi-Fi off when the hotspot starts, the answer can be lost: ask how
  the hotspot is a minute later.

## Set up each computer, once

1. With the phone's hotspot on, join it from the computer and keep **Auto-Join** on.
2. On a Mac, open the hotspot's details in Wi-Fi settings and turn on **Low data mode**.
3. A computer that sleeps answers nobody, and one that runs flat waits at its login screen. On a Mac,
   keep AgentHQ open and, under **This computer**, leave **Keep this Mac reachable** on and press
   **Set up…** beside **Wake when the charger is back** (it takes the Mac password once). The Mac then
   stays awake on battery down to 30% with the lid open, sleeps below that, and wakes when power
   returns. See [DESKTOP.md](DESKTOP.md#keeping-the-mac-reachable).

   On a Mac without the app, this stays awake on the charger and wakes it when power returns:

   ```bash
   sudo pmset -c sleep 0
   sudo pmset -a acwake 1 disablesleep 0
   ```

   It sleeps on battery, so the hotspot is no use to it until power is back.

## What happens in a cut

- After 3 minutes without Wi-Fi the hotspot comes on, and the phone shows a notice with **Turn off**.
- When home Wi-Fi is back and its internet has worked for a minute, the hotspot goes off and the computers
  return to home Wi-Fi.
- A phone that cannot see Wi-Fi while its hotspot runs turns the hotspot off for a minute every 15 minutes
  to look, so the computers drop for that minute.
- It stops by itself after 3 GB of the phone's mobile data in one cut, or when the phone's battery reaches
  15% and it is not charging.
- If something else turns the hotspot off, such as Android's own timer, HQ tries again after 15 minutes.
- HQ only ever turns off a hotspot it turned on. One you switched on yourself is left alone.
- Away from home nothing happens: the last Wi-Fi the phone was on has to be home.

## Limits

- A cut of the internet line with the router still on changes nothing: the computers stay on the router.
- Home is told apart by the router's address and name servers, not its name, so another router set up the
  same way counts as home. Tap **Use this Wi-Fi as home** after changing routers.
- Some carriers make Android ask them before a hotspot starts, and then only you can turn it on.
- Not yet tried on a real phone or through a real power cut.
