**A helper's private `az` login copy is no longer refused for a big extension folder.** The host
copied the whole `~/.azure` under a 64 MB cap, so a person with a few `az` extensions installed
(`aks-preview` alone is tens of megabytes) got no copy at all, silently: the helper saw an empty
`AZURE_CONFIG_DIR` and a plain `az` failure. The sign-in files are now copied first, the extensions one
at a time while they fit, an unreadable cache file is skipped, and when no copy can be made the reason
is written to `.hq-cloud/azure.error` beside where it would be.
