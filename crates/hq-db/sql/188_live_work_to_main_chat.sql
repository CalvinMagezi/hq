-- Live work that still points at an earlier chat reports into the main chat.
--
-- Before the one main chat, a session handed off from outside HQ (and an unthreaded chat message)
-- opened a chat of its own, and the session's finished turns, questions and Drive went there. Those
-- chats are no longer listed anywhere, so a helper still running, or a coder job still working,
-- would report into a place the owner never looks. Only things still running are moved. Every
-- earlier chat and every message in it stays exactly as it is, and Private chats and chats that
-- belong to a relay or a machine are left alone. Nothing happens until the main chat exists.
UPDATE harness_sessions
   SET owner_thread = (SELECT thread_id FROM chat_threads WHERE thread_type = 'main')
 WHERE status = 'running'
   AND owner_thread IN (SELECT thread_id FROM chat_threads WHERE thread_type = 'user' AND private = 0)
   AND EXISTS (SELECT 1 FROM chat_threads WHERE thread_type = 'main');

UPDATE coder_jobs
   SET origin_thread = (SELECT thread_id FROM chat_threads WHERE thread_type = 'main')
 WHERE phase IN ('queued', 'working')
   AND origin_thread IN (SELECT thread_id FROM chat_threads WHERE thread_type = 'user' AND private = 0)
   AND EXISTS (SELECT 1 FROM chat_threads WHERE thread_type = 'main');
