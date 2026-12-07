**A helper's denied command can now be allowed from your inbox.** When a helper's command policy
refuses a command it needs (a `git push`, an `rm -r`), it can ask with `command_request`. You get
one card naming the helper, the rule and the exact command; your yes lets that one line run for that
session, which restarts once to pick it up. A worker a helper started asks its parent first, and the
parent decides whether to bother you. Nothing else changes: any other command is still judged by the
policy, and a helper can never approve for you.
