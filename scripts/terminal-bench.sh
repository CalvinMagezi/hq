#!/usr/bin/env bash
# How fast does a terminal take heavy output? Run the same script in each terminal you want to compare
# (HQ's Terminals, Ghostty, herdr, Terminal.app) and compare the three lines it prints. Each time is
# wall clock for the program to finish writing, which is limited by how fast the terminal reads.
#
#   scripts/terminal-bench.sh          # about 35 MB of output in total, a few seconds
#
# Needs only perl (on every Mac and Linux box). Writes its test files under a temp dir and removes them.
set -euo pipefail
[ -t 1 ] || { echo "run this in a terminal, not a pipe" >&2; exit 2; }
exec perl -MTime::HiRes=time -MFile::Temp=tempdir -e '
my $d = tempdir(CLEANUP => 1);
sub write_file { my ($n, $fn) = @_; open(my $f, ">", "$d/$n") or die; $fn->($f); close $f; -s "$d/$n" }

# 1. plain text, 20 MB: what `cat`, `git log` and build logs look like.
my $plain = write_file("plain", sub { my $f = shift;
  print $f sprintf("line %07d the quick brown fox jumps over the lazy dog 0123456789 abcdefghijklmnopqrstuvwxyz\r\n", $_) for 1 .. 200_000 });

# 2. colour on every few characters, 7 MB: diffs, linters, highlighted code.
my $sgr = write_file("sgr", sub { my $f = shift;
  for my $i (1 .. 60_000) { my ($c, $k) = (31 + $i % 7, 16 + $i % 200);
    print $f "\e[${c}m\e[1mfn\e[0m \e[38;5;${k}mvalue_$i\e[0m = \e[48;2;" . ($i % 60) . ";30;40m  compute($i, \"text\")  \e[0m // \e[2mcomment $i\e[0m\r\n" } });

# 3. a block of 30 lines redrawn in place 3000 times: how Claude Code, htop and progress bars repaint.
my $redraw = write_file("redraw", sub { my $f = shift;
  for my $n (0 .. 2999) { print $f join("\r\n", map { "\e[2K\e[38;5;" . (($n + $_) % 200 + 16) . "m" . ("#" x (($n * 3 + $_ * 7) % 60)) . "\e[0m status $n row $_ \e[2m" . ("." x 20) . "\e[0m" } 0 .. 29) . "\e[30A\r" } });

my @rows;
for my $t (["plain text", "plain", $plain], ["colour", "sgr", $sgr], ["redraw 3000 frames", "redraw", $redraw]) {
  system("clear");
  my $t0 = time; system("cat", "$d/$t->[1]"); my $s = time - $t0;
  push @rows, sprintf("%-20s %6.1f MB in %6.2f s = %7.1f MB/s", $t->[0], $t->[2] / 1e6, $s, $t->[2] / 1e6 / $s);
}
system("clear");
print "$_\n" for @rows;
print "\nSame script, same machine, different terminal: compare the right-hand column.\n";
'
