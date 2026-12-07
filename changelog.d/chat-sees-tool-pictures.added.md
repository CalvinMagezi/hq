**HQ's chat can look at a picture a tool returns.** A new `look_at_image` tool shows the chat model a
picture from the vault, such as a slide or page from `office_export png`, scaled down to 1,280 pixels
on its longest side. The model can now render a file it made, look at it and fix what is wrong. Pictures
reach the model only on families that take images (Claude, GPT-4o and later, Gemini); any other model
gets a line saying so and can use `ocr_extract_text`. A request carries at most four tool pictures, and
none from before the model last answered in words, so a long chat does not keep paying for them. Your
own attached photos are unchanged. Looking at a picture counts as reading outside content, like reading
a note.
