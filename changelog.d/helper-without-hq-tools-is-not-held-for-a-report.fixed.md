**A helper with no HQ tools is no longer treated as missing its report.** When an agent that cannot call
`report_done` (Cursor, Antigravity or pi in a terminal) finishes, HQ reads its output and closes it, instead
of keeping it open and asking you about a report it could never make.
