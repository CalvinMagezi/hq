**A click in the Terminals window no longer waits on git.** With eight repositories open, the first click after a quiet moment took about half a second; it now takes about 10 ms. An idle window starts no git until something in a repository changes, and a branch switch shows in the sidebar within two seconds instead of up to eight.

Starting a helper on a new branch in a large repository no longer freezes the rest of the window while git makes the folder.
