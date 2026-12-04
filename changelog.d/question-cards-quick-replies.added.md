**Question cards have answer buttons.** When HQ or a helper asks you something ("should I restart the
session so it can run `bun install`?"), the card now shows two or three tap answers and a "Something
else" that opens the box on that card, in the web app and on the phone. A tap sends exactly that
text as your reply to that card, and the card then shows what you answered. The answers come from
whoever wrote the question (HQ's own reply, or the helper through `report_blocked` with `replies`);
a plain yes/no question with none gets Yes and No. A question about access, a login, money,
deleting or overwriting something, or production gets no buttons: those keep their approval card.
