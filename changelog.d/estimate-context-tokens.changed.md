**HQ uses less memory and a smaller download.** Context assembly now estimates token counts instead of
loading OpenAI's token tables, which took up to 76 MB of memory after the first chat and 5 MB of the
`hq` binary. The tables were applied to every model, Claude and Gemini included, so the count was an
estimate there anyway. The estimate keeps its 10% margin, so prompts still fit the model's window.
This matters most on phones with 2 to 3 GB of memory.
