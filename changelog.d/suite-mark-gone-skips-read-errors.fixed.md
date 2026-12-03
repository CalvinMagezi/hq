**A read error no longer marks a note's original as gone.** The storage pass used to treat any
error while looking for a set-aside original as "not there", so a transient I/O problem could make a
note stop promising a file that was still in the trash. It now skips the note and says so.
