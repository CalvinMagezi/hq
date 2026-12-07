**The agent host can show a live window onto a pane.** `agent.attach` turns a connection into a
stream: the screen as it is, the rows that scrolled off, then every byte of new output, with typing and
resizing coming back. A viewer that falls behind is cut loose without slowing the pane or anyone else.
