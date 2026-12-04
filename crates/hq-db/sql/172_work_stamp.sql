-- Topics R1 (docs/TOPICS_CONTRACT.md, section 1): stamp `meta.work` on the messages HQ wrote about a
-- piece of work before the stamp existed, so grouping covers history too. New messages are stamped
-- at write time (`hq_db::work_stamp`). The same reading is done here in SQL, once:
--
--   * a session driver's post carries `driver.session_id` (mode `drive` is a reply to a turn the
--     driver started, anything else is an update);
--   * the old "HQ started driving" line carries `kind: drive_on` and `session_id`, and becomes a
--     notice (so it leaves the model's history) with the same subject;
--   * a finished task's line is a notice `task_done` whose subject is the task id.
--
-- The task is the session's `mission_id` and the initiative is the task's. An id that cannot be
-- found is left out (`json_patch` drops null members). Rows that already have `work` are skipped.
-- Only rows that mention the keys are touched, so a phone does not rewrite its whole chat table.

UPDATE chat_messages
   SET meta = json_patch(meta, json_object('work', json_patch('{}', json_object(
         'session_id', json_extract(meta, '$.driver.session_id'),
         'task_id', (SELECT mission_id FROM harness_sessions
                      WHERE id = json_extract(meta, '$.driver.session_id')),
         'initiative_id', (SELECT t.initiative_id FROM tasks t
                            WHERE t.id = (SELECT mission_id FROM harness_sessions
                                           WHERE id = json_extract(meta, '$.driver.session_id'))),
         'kind', CASE json_extract(meta, '$.driver.mode') WHEN 'drive' THEN 'driver_reply' ELSE 'driver_update' END))))
 WHERE meta LIKE '%"driver"%'
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.driver.session_id') END IS NOT NULL
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.work') END IS NULL;

UPDATE chat_messages
   SET meta = json_patch(meta, json_object(
         'notice', json_object('kind', 'drive_on', 'subject', json_extract(meta, '$.session_id')),
         'work', json_patch('{}', json_object(
           'session_id', json_extract(meta, '$.session_id'),
           'task_id', (SELECT mission_id FROM harness_sessions WHERE id = json_extract(meta, '$.session_id')),
           'initiative_id', (SELECT t.initiative_id FROM tasks t
                              WHERE t.id = (SELECT mission_id FROM harness_sessions
                                             WHERE id = json_extract(meta, '$.session_id'))),
           'kind', 'drive_on'))))
 WHERE meta LIKE '%"drive_on"%'
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.kind') END = 'drive_on'
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.session_id') END IS NOT NULL
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.work') END IS NULL;

UPDATE chat_messages
   SET meta = json_patch(meta, json_object('work', json_patch('{}', json_object(
         'task_id', json_extract(meta, '$.notice.subject'),
         'initiative_id', (SELECT t.initiative_id FROM tasks t WHERE t.id = json_extract(meta, '$.notice.subject')),
         'kind', 'task_done'))))
 WHERE meta LIKE '%"task_done"%'
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.notice.kind') END = 'task_done'
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.notice.subject') END IS NOT NULL
   AND CASE WHEN json_valid(meta) THEN json_extract(meta, '$.work') END IS NULL;
