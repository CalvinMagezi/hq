**A small safety reserve keeps HQ saving when storage runs out.** HQ now holds a 32 MB file beside
its database and deletes it the moment free space runs low or a write meets a full disk, so chats,
notes and the inbox keep saving while you clear space. You get one plain notice a day ("Storage is
almost full") with what to free, and HQ sets the reserve aside again by itself once about 256 MB is
free. Not made on a disk under 2 GB, left out of backups, and switched off with
`disk_reserve.enabled: false`.
