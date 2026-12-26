**Publish apps from your own computer.** List a port under `edge_apps` and `hq edge` gives it an
HTTPS address with its own certificate. A name of your own, such as `example.org`, can point at it
too (`edge.domains` on the forwarder). TLS ends on your computer, and nothing is published until you
list it. See `docs/EDGE.md`, "Your apps".
