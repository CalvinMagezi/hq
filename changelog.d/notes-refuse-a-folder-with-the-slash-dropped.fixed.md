**A note can no longer land in a folder with the slash dropped.** Writing a new note into
`Notebooks/ProjectsChamuka/` (meant `Projects/Chamuka`) or `NotebooksProjects/` is now refused with
the folder it was meant for, by every note tool, and `vault_note` goes through the same writer as the
rest. Editing a note already in such a folder still works. The notes check also lists a slipped
folder that has no matching nested folder, which it missed before (41 notes in three folders).
