**An Antigravity limit with no reset time no longer reads "resets ".** `agy /quota` leaves the reset
column empty for a limit that has not started counting, and the usage row ended in a dangling
"100% left, resets". It now says "100% left".
