**A model call that breaks before it answers is sent again by itself.** A dropped connection, a
server fault or a short "too many requests" is retried up to twice, waiting as long as the service
asks (up to ten seconds), on every kind of model connection. Before, a chat on GitHub Copilot, on
Claude or on the Responses API failed at the first dropped connection, and a bad key or a refused
message was pointlessly sent twice elsewhere.

A Copilot sign-in token that ran out while the phone or laptop slept is renewed and the message goes
through, a chat that outgrew a Copilot model makes room for itself instead of ending in an error, and
a long reply over the Responses API or from Claude is no longer cut after five minutes. When a
service turns a message down or the account is out of credit, the reply says so.
