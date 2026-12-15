**A CI watch now wakes HQ when it settles.** When a pull request you asked HQ to watch fails, HQ
starts a turn in that chat with the failing checks and a bounded slice of the failure output, which
it treats as untrusted text. A runner or network flake is re-run at most twice and watched again; a
real failure is shown line by line so HQ can start a helper or propose a fix. When CI goes green, HQ
checks mergeability and shows the merge card, which still waits for your approval. The same failure
on the same commit never wakes HQ twice.
