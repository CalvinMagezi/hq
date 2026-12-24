**A backup restores on a Mac even when two notes differ only in capital letters.** A Mac's disk treats `Note.md` and `note.md` as one name, and the whole restore used to stop there. Now the second becomes `note (2).md` and the restore says so. Everything restored is on the disk before it says it is done.

`hq backup verify` and `hq restore` also take a folder of backups and use the newest one in it.
