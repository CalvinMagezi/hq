**Test a site on a real Android phone, signed in.** Plug the phone into a computer HQ is connected to, name it, and the same
test browser runs there: HQ signs in from the Lockbox, the card names the phone, the computer and the browser app, and neither
the model nor `adb` ever holds the password. It runs in a separate browser app that you install once (Chrome Dev), and never
connects to your own Chrome, so your tabs, history and sign-ins stay out of reach. The app has to prove who it is before a
login is typed.
