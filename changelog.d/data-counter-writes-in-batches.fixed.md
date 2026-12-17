**Streaming a reply no longer writes to storage on every frame.** The data counter wrote to the
browser's storage twice for each frame of a reply and for each request, and built the date formatter
again each time: about 0.45 ms of the page per frame, and an 81 MB write-ahead file in one Mac window's
storage. Counts now wait in memory and are written every five seconds and when the window is hidden
(the Data used page still reads them at once), and the "saved data" time is written at most every ten
seconds.
