**Search answers with the part of a note that says it.** A hit names the heading and lines that
matched and says whether the match is strong, weak or none, and `vault_read` takes a `heading`. Any
word may match, so one missing word no longer hides a note, and each section has its own meaning
vector. Write tools take `answers` (questions a note answers) and `summary`. HQ builds the section
index and its vectors on the charger, then keeps it current as notes change.
