-- What an outside agent is told about a request it raised: the owner's own words with a no, and
-- how the approved call ended, and the call behind the card as JSON.
ALTER TABLE value_items ADD COLUMN answer_note TEXT;
ALTER TABLE value_items ADD COLUMN run_outcome TEXT;
ALTER TABLE value_items ADD COLUMN run_detail TEXT;
ALTER TABLE value_items ADD COLUMN held_call TEXT;
