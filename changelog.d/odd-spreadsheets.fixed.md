**Odd and damaged spreadsheets no longer strain or stop HQ.** A sheet with one stray value far below or to
the right of the rest was laid out in full, blanks included, so a file of one kilobyte could take almost
5 GB of memory; HQ now reads only the cells that hold something. A date cell with an impossible number
shows the number, and a damaged old `.xls` file is refused in plain words. Both used to make HQ quit.
