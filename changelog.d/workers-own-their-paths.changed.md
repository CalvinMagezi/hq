**A worker's paths are its own.** When a helper starts a worker in its own folder and gives it
`owns` paths, the helper may no longer own paths inside them, and an edit of its own inside a running
worker's paths shows in its turn record and its status. The worker's paths are also written as an
advisory claim on the machine that runs HQ, so the `hq space` pre-edit hook warns whoever is about to
edit there. Nothing is locked; the start-time refusal of overlapping writers is unchanged.
