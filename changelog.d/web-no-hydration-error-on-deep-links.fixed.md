**Opening Notes, Inbox or Settings straight from a link no longer redraws the whole page.** The page
shell always says "Chat" in its title and the saved-copy strip could appear in it, so React
rejected the shell on those pages and drew everything again. The title and the strip now wait for the
page to hydrate. The strip also no longer asks another part of the page to redraw while it is drawing. Opening Tasks directly no longer does it either: its shared style file moved into the main stylesheet, so the page head matches the shell.
