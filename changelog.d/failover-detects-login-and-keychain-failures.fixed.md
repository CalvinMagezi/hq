**A helper that cannot sign in now moves to the next lane.** Login, token-refresh and Keychain
failures are found even when the terminal wraps the message over several lines, and on blocked and
idle screens as well as finished ones, so HQ no longer types a prompt into a login screen. A turn
that changed nothing no longer counts as work just because it ended. A Keychain refresh failure is
reported as a sandbox problem with the Keychain rather than as an invalid login.
