**The Mac's backup copy runs by itself, and a stopped one is noticed.** `hq backup pull --schedule` sets up an
hourly login job on a Mac (or prints the cron line elsewhere), so the copies of the phone's backups no longer depend
on a hand-written job. If a computer that used to pull stops for three days while newer backups exist, the phone's
weekly backup check adds one inbox item saying so.
