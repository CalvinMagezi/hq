**The bridge log is no longer 89% one warning.** On a computer whose router gives a different outside
address per destination, `hq bridge serve` logged "IPv4 address detected by QAD varies by destination"
every few seconds (235,000 lines in seven weeks on one Mac), burying the lines that say why a phone did
not answer. That warning is now left out; everything else still logs.
