**A device showing another HQ keeps what it has fetched.** It reached that HQ on a new local port
after each start, so the web view treated it as a new site: it fetched the whole app again over the
link and began with an empty saved copy. The port now stays the same.
