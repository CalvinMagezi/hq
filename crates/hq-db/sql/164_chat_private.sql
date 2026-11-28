-- A chat the owner marked Private: HQ brings up no memory in it and learns nothing from it. For a
-- phone or screen two people share, which one login cannot tell apart. Off for every chat until
-- the owner turns it on.
ALTER TABLE chat_threads ADD COLUMN private INTEGER NOT NULL DEFAULT 0;
