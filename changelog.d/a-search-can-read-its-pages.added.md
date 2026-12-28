**A search can read its own top pages.** `web_search` takes `read` (up to 4): it opens that many
results and returns the parts that match the question, so one call does what took a search and
several fetches. A page that refuses is named with its reason and the rest still come back.
