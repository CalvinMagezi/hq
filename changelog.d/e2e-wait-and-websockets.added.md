**Test runs can wait for a live page.** The `e2e` tool has a `wait` action (up to 20 seconds) that lets a page answer
late, such as a chat reply arriving over a socket, before you `look` again. The own engine now opens real
WebSockets through the same address list as everything else.
