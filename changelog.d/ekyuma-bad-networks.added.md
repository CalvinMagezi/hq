**Our own engine tests a bad network too.** A test run on `engine: ekyuma` can now go offline, on 2g
or 3g or a dropping connection, count the data it used and fail over a limit, and it keeps what a
page stored from one page to the next. It keeps no offline copy of an app, so a run that names a
network and signs in nowhere still uses Chromium unless it asks for ekyuma. Computers need their host
program updated first.
