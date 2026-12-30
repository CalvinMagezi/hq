use super::*;

pub fn create_task(
    conn: &Connection,
    id: &str,
    initiative_id: &str,
    new: &NewTask,
) -> Result<Task> {
    crate::goals::refuse_filing(conn, initiative_id)?;
    validate_schedule(new.start_date, new.due_date)?;
    let priority = new.priority.map(canonical_priority).transpose()?;
    if let Some(minutes) = new.estimate_minutes {
        validate_estimate(minutes)?;
    }
    let parent_id = match new.parent_task_id {
        Some(parent) => Some(resolve_parent(conn, parent, initiative_id)?.id),
        None => None,
    };
    let external = external_key(conn, initiative_id, new.external_id)?;
    let display_id = next_display_id(conn, initiative_id)?;
    conn.execute(
        "INSERT INTO tasks (id, initiative_id, display_id, title, description, priority, due_date, \
         created_by, parent_task_id, start_date, external_id, external_space_id, estimate_minutes, \
         long_horizon)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            id,
            initiative_id,
            display_id,
            new.title,
            new.description,
            priority,
            new.due_date,
            new.created_by,
            parent_id,
            new.start_date,
            external.as_ref().map(|(_, ext)| ext),
            external.as_ref().map(|(space, _)| space),
            new.estimate_minutes,
            new.long_horizon as i64
        ],
    )?;
    set_tags(conn, id, new.tags)?;
    set_assignees(conn, id, new.assignees)?;
    surface(conn, id)?;
    notify_on_ok(
        conn,
        get_task(conn, id)?
            .ok_or_else(|| anyhow::anyhow!("task {id} vanished immediately after creation")),
    )
}

/// Longest accepted `external_id`.
pub const MAX_EXTERNAL_ID_LEN: usize = 200;

/// The (space id, trimmed external id) a new task is keyed under. A blank id
/// means no key; one over the length cap is an error rather than truncated, so
/// two long ids can never collide silently.
pub(super) fn external_key(
    conn: &Connection,
    initiative_id: &str,
    external_id: Option<&str>,
) -> Result<Option<(String, String)>> {
    let Some(ext) = external_id.map(str::trim).filter(|e| !e.is_empty()) else {
        return Ok(None);
    };
    if ext.chars().count() > MAX_EXTERNAL_ID_LEN {
        anyhow::bail!("external_id is longer than {MAX_EXTERNAL_ID_LEN} characters");
    }
    let space: String = conn.query_row(
        "SELECT space_id FROM initiatives WHERE id = ?1",
        params![initiative_id],
        |r| r.get(0),
    )?;
    Ok(Some((space, ext.to_string())))
}

/// The task a space already holds under `external_id`.
pub fn find_by_external_id(
    conn: &Connection,
    space_id: &str,
    external_id: &str,
) -> Result<Option<Task>> {
    let task = conn
        .query_row(
            &format!(
                "SELECT {TASK_COLS} FROM tasks t WHERE t.external_space_id = ?1 AND t.external_id = ?2"
            ),
            params![space_id, external_id.trim()],
            row_to_task,
        )
        .optional()?;
    hydrate_one(conn, task)
}

/// `create_task`, except a task already keyed by the same `external_id` in the
/// initiative's space is returned instead of a duplicate. The flag says whether
/// a task was created. The unique index settles a race between two writers.
pub fn create_task_dedup(
    conn: &Connection,
    id: &str,
    initiative_id: &str,
    new: &NewTask,
) -> Result<(Task, bool)> {
    let key = external_key(conn, initiative_id, new.external_id)?;
    let existing = |key: &Option<(String, String)>| match key {
        Some((space, ext)) => find_by_external_id(conn, space, ext),
        None => Ok(None),
    };
    if let Some(task) = existing(&key)? {
        // Filing open work again is work resuming on it: it must not stay hidden.
        if task.status == STATUS_COMPLETE {
            return Ok((task, false));
        }
        surface(conn, &task.id)?;
        let fresh = get_task(conn, &task.id)?.unwrap_or(task);
        return Ok((fresh, false));
    }
    match create_task(conn, id, initiative_id, new) {
        Ok(task) => Ok((task, true)),
        // A concurrent writer took the key between the lookup and the insert.
        Err(e) => existing(&key)?.map(|t| (t, false)).ok_or(e),
    }
}

pub fn get_task(conn: &Connection, id_or_display_id: &str) -> Result<Option<Task>> {
    let task = conn
        .query_row(
            &format!("SELECT {TASK_COLS} FROM tasks t WHERE t.id = ?1 OR t.display_id = ?1"),
            params![id_or_display_id],
            row_to_task,
        )
        .optional()?;
    hydrate_one(conn, task)
}

type SqlParams = Vec<Box<dyn rusqlite::types::ToSql>>;

/// Most search words considered; the rest are ignored.
const MAX_SEARCH_WORDS: usize = 8;

/// Priority as a sortable rank: urgent first, and a task with no priority counts as normal.
pub(super) const PRIORITY_RANK_SQL: &str =
    "CASE t.priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'low' THEN 3 ELSE 2 END";

fn order_by(sort: TaskSort) -> String {
    match sort {
        TaskSort::Updated => {
            "t.updated_at DESC, t.created_at DESC, t.display_id DESC, t.id DESC".to_string()
        }
        TaskSort::Activity => {
            "COALESCE((SELECT a.at FROM task_last_activity a WHERE a.task_id = t.id), \
             datetime(t.created_at)) DESC, t.created_at DESC, t.display_id DESC, t.id DESC"
                .to_string()
        }
        TaskSort::Created => "t.created_at DESC, t.display_id DESC, t.id DESC".to_string(),
        TaskSort::Priority => {
            format!("{PRIORITY_RANK_SQL}, t.due_date IS NULL, t.due_date, t.created_at, t.id")
        }
    }
}

/// The `FROM ... WHERE ...` text and its parameters for a filter, shared by the
/// page query and the count so the two can never disagree.
fn filter_sql(filter: &TaskFilter) -> (String, SqlParams) {
    let mut sql = String::from("FROM tasks t JOIN initiatives i ON i.id = t.initiative_id");
    let mut conditions: Vec<&'static str> = vec![if filter.archived {
        "t.archived_at IS NOT NULL"
    } else {
        "t.archived_at IS NULL"
    }];
    let mut vals: SqlParams = Vec::new();

    if let Some(condition) = shelf_condition(filter.shelf) {
        sql.push_str(SHELF_PARENT_JOIN);
        conditions.push(condition);
    }

    if let Some(tag) = &filter.tag {
        sql.push_str(" JOIN task_tags tg ON tg.task_id = t.id");
        conditions.push("tg.tag = ?");
        vals.push(Box::new(tag.clone()));
    }
    if let Some(assignee) = &filter.assignee {
        sql.push_str(" JOIN task_assignees ta ON ta.task_id = t.id");
        conditions.push("ta.assignee = ?");
        // Stored names are cleaned, so the name asked for is cleaned the same way.
        vals.push(Box::new(super::leases::clean_label(assignee)));
    }
    if let Some(since) = &filter.updated_since {
        conditions.push("t.updated_at > ?");
        vals.push(Box::new(since.clone()));
    }
    if let Some(ids) = &filter.ids {
        // One JSON parameter, not one placeholder per id, so a long list cannot hit SQLite's limit.
        conditions.push("t.id IN (SELECT value FROM json_each(?))");
        vals.push(Box::new(
            serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_string()),
        ));
    }
    for word in filter
        .search
        .iter()
        .flat_map(|s| s.split_whitespace())
        .take(MAX_SEARCH_WORDS)
    {
        conditions.push(
            "(t.title LIKE ? ESCAPE '\\' OR t.description LIKE ? ESCAPE '\\' OR t.display_id LIKE ? ESCAPE '\\')",
        );
        let pattern = format!(
            "%{}%",
            word.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        for _ in 0..3 {
            vals.push(Box::new(pattern.clone()));
        }
    }
    if let Some(space_id) = &filter.space_id {
        conditions.push("i.space_id = ?");
        vals.push(Box::new(space_id.clone()));
    }
    if let Some(initiative_id) = &filter.initiative_id {
        conditions.push("t.initiative_id = ?");
        vals.push(Box::new(initiative_id.clone()));
    }
    if let Some(status) = &filter.status {
        conditions.push("t.status = ?");
        vals.push(Box::new(status.clone()));
    }
    if let Some(priority) = &filter.priority {
        let wanted = canonical_priority(priority).map_or_else(|_| priority.clone(), str::to_string);
        conditions.push("t.priority = ?");
        vals.push(Box::new(wanted));
    }
    match &filter.parent_task_id {
        Some(Some(parent)) => {
            conditions
                .push("t.parent_task_id = (SELECT id FROM tasks WHERE id = ? OR display_id = ?)");
            vals.push(Box::new(parent.clone()));
            vals.push(Box::new(parent.clone()));
        }
        Some(None) => conditions.push("t.parent_task_id IS NULL"),
        None => {}
    }
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }
    (sql, vals)
}

/// One page of tasks, newest activity first. Page with `limit` and `offset`
/// and read `count_tasks` for the total, so a list longer than a page is never
/// silently cut.
pub fn list_tasks(conn: &Connection, filter: &TaskFilter) -> Result<Vec<Task>> {
    let (from_where, vals) = filter_sql(filter);
    let limit = filter
        .limit
        .unwrap_or(MAX_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT);
    let sql = format!(
        "SELECT {TASK_COLS} {from_where} \
         ORDER BY {} LIMIT {limit} OFFSET {}",
        order_by(filter.sort),
        filter.offset.min(i64::MAX as usize)
    );
    let mut stmt = conn.prepare(&sql)?;
    let param_refs: Vec<&dyn rusqlite::types::ToSql> = vals.iter().map(|b| b.as_ref()).collect();
    let mut tasks = stmt
        .query_map(param_refs.as_slice(), row_to_task)?
        .collect::<rusqlite::Result<Vec<Task>>>()?;
    hydrate(conn, &mut tasks)?;
    Ok(tasks)
}

/// How many tasks match the filter, ignoring its `limit` and `offset`.
/// Tasks completed at or after `since` (see `normalize_since`). An edit after completion does
/// not count a task again.
pub fn count_completed_since(conn: &Connection, since: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM tasks WHERE status = ?1 AND datetime(completed_at) >= datetime(?2)",
        params![STATUS_COMPLETE, normalize_since(since)?],
        |r| r.get(0),
    )?)
}

pub fn count_tasks(conn: &Connection, filter: &TaskFilter) -> Result<i64> {
    let (from_where, vals) = filter_sql(filter);
    let param_refs: Vec<&dyn rusqlite::types::ToSql> = vals.iter().map(|b| b.as_ref()).collect();
    Ok(conn.query_row(
        &format!("SELECT COUNT(*) {from_where}"),
        param_refs.as_slice(),
        |r| r.get(0),
    )?)
}

/// Checks the parent and schedule a patch would produce against the task's
/// current state, before anything is written.
pub(super) fn validate_patch(conn: &Connection, current: &Task, patch: &TaskPatch) -> Result<()> {
    if let Some(status) = &patch.status {
        validate_status(status)?;
    }
    if let Some(Some(priority)) = &patch.priority {
        validate_priority(priority)?;
    }
    if let Some(Some(minutes)) = patch.estimate_minutes {
        validate_estimate(minutes)?;
    }
    let sets_block_text = matches!(&patch.blocked_reason, Some(Some(t)) if !t.trim().is_empty())
        || matches!(&patch.waiting_on, Some(Some(t)) if !t.trim().is_empty());
    let ends_blocked = patch.status.as_deref().unwrap_or(&current.status) == STATUS_BLOCKED;
    if sets_block_text && !ends_blocked {
        hq_core::refuse!("blocked_reason and waiting_on only apply to a blocked task");
    }
    let start = match &patch.start_date {
        Some(v) => v.as_deref(),
        None => current.start_date.as_deref(),
    };
    let due = match &patch.due_date {
        Some(v) => v.as_deref(),
        None => current.due_date.as_deref(),
    };
    // Only re-validate the format of dates this patch actually sets, so a
    // legacy value already in the row can't block an unrelated edit.
    if let Some(Some(v)) = &patch.start_date {
        validate_date("start_date", v)?;
    }
    if let Some(Some(v)) = &patch.due_date {
        validate_date("due_date", v)?;
    }
    if patch.start_date.is_some() || patch.due_date.is_some() {
        validate_schedule(start, due)?;
    }

    let Some(Some(parent)) = &patch.parent_task_id else {
        return Ok(());
    };
    let parent_task = resolve_parent(conn, parent, &current.initiative_id)?;
    if parent_task.id == current.id {
        hq_core::refuse!("a task cannot be its own parent");
    }
    if current.subtask_count > 0 {
        hq_core::refuse!(
            "{} has sub-tasks, so it cannot become a sub-task itself",
            current.display_id
        );
    }
    Ok(())
}

/// Claim-safe update: when `expected_status` is set, the underlying `UPDATE`
/// carries `AND status = ?`, so two agents racing the same transition (e.g.
/// both claiming a `to_do` task) have exactly one winner — the loser's
/// `rows_affected() == 0` surfaces as an error instead of silently
/// overwriting the winner's write.
pub fn update_task(
    conn: &Connection,
    id: &str,
    patch: &TaskPatch,
    expected_status: Option<&str>,
) -> Result<Task> {
    update_task_as(conn, id, patch, expected_status, &WriteCtx::default())
}

/// `update_task`, recording `ctx` as the actor of any status event it writes.
pub fn update_task_as(
    conn: &Connection,
    id: &str,
    patch: &TaskPatch,
    expected_status: Option<&str>,
    ctx: &WriteCtx,
) -> Result<Task> {
    // The write lock is taken before the status read, so "did the status
    // change" is decided on the same state the UPDATE then modifies.
    in_write_tx(conn, |conn| {
        apply_update(conn, id, patch, expected_status, ctx, Guard::Verification)
    })
}

/// Completes a parent whose sub-tasks were each accepted. Only the roll-up calls this: the
/// acceptance it rests on already happened below, so the completion guard is not asked again.
pub(super) fn close_parent(conn: &Connection, id: &str, from: &str) -> Result<Task> {
    let patch = TaskPatch {
        status: Some(STATUS_COMPLETE.to_string()),
        ..Default::default()
    };
    let ctx = WriteCtx {
        actor: Some(super::rollup::ROLLUP_ACTOR),
        ..Default::default()
    };
    in_write_tx(conn, |conn| {
        apply_update(conn, id, &patch, Some(from), &ctx, Guard::SubTasksAccepted)
    })
}

/// What stands between a write and `complete`.
#[derive(Clone, Copy, PartialEq)]
enum Guard {
    Verification,
    SubTasksAccepted,
}

/// The set after `add` and `remove`, in the order it was in, with additions at the end.
/// `norm` brings an entry to the form the set stores (assignees are cleaned labels).
fn merged(
    current: &[String],
    add: &[String],
    remove: &[String],
    norm: impl Fn(&str) -> String,
) -> Vec<String> {
    let remove: Vec<String> = remove.iter().map(|r| norm(r)).collect();
    let mut out: Vec<String> = current
        .iter()
        .filter(|c| !remove.contains(c))
        .cloned()
        .collect();
    for a in add {
        let a = norm(a);
        if !a.is_empty() && !out.contains(&a) && !remove.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// Refuses an update whose `if_version` is not the task's current version, and says what the
/// task looks like now so the caller can merge instead of guessing.
fn check_version(current: &Task, patch: &TaskPatch) -> Result<()> {
    let Some(sent) = patch.if_version else {
        return Ok(());
    };
    if sent == current.version {
        return Ok(());
    }
    hq_core::refuse!(
        "{} changed since you read it (you sent version {sent}, it is now {}): status {}, priority {}, \
         assignees [{}], tags [{}], updated {}. Read it again and apply your change to that",
        current.display_id,
        current.version,
        current.status,
        current.priority.as_deref().unwrap_or("none"),
        current.assignees.join(", "),
        current.tags.join(", "),
        current.updated_at
    )
}

fn apply_update(
    conn: &Connection,
    id: &str,
    patch: &TaskPatch,
    expected_status: Option<&str>,
    ctx: &WriteCtx,
    guard: Guard,
) -> Result<Task> {
    let current = get_task(conn, id)?.ok_or_else(|| anyhow::anyhow!("task {id} not found"))?;
    if current.archived_at.is_some() {
        hq_core::refuse!(
            "{} is archived; restore it before changing it",
            current.display_id
        );
    }
    check_version(&current, patch)?;
    validate_patch(conn, &current, patch)?;
    // Work cannot start on a task the owner or a rule set aside; lift the hold first.
    if current.hold.is_some() && patch.status.as_deref() == Some(STATUS_IN_PROGRESS) {
        hold::refuse_if_held(&current)?;
    }
    // The one edge into complete is guarded: when verification is enforced for the task's tier,
    // only a passing verdict or the owner may take it there.
    let completion = if guard == Guard::Verification
        && patch.status.as_deref() == Some(STATUS_COMPLETE)
        && current.status != STATUS_COMPLETE
    {
        Some(verification::authorize_completion(conn, &current, ctx)?)
    } else {
        None
    };

    // 'static: only literals can become part of the statement text.
    let mut sets: Vec<&'static str> = vec!["updated_at = datetime('now')"];
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(title) = &patch.title {
        sets.push("title = ?");
        vals.push(Box::new(title.clone()));
    }
    if let Some(description) = &patch.description {
        sets.push("description = ?");
        vals.push(Box::new(description.clone()));
    }
    if let Some(status) = &patch.status {
        sets.push("status = ?");
        vals.push(Box::new(status.clone()));
    }
    if let Some(priority) = &patch.priority {
        let stored = priority.as_deref().map(canonical_priority).transpose()?;
        sets.push("priority = ?");
        vals.push(Box::new(stored));
    }
    if let Some(due_date) = &patch.due_date {
        sets.push("due_date = ?");
        vals.push(Box::new(due_date.clone()));
    }
    if let Some(start_date) = &patch.start_date {
        sets.push("start_date = ?");
        vals.push(Box::new(start_date.clone()));
    }
    if let Some(minutes) = &patch.estimate_minutes {
        sets.push("estimate_minutes = ?");
        vals.push(Box::new(*minutes));
    }
    if let Some(reason) = &patch.blocked_reason {
        sets.push("blocked_reason = ?");
        vals.push(Box::new(
            reason
                .as_deref()
                .map(|r| clean_block_text("blocked_reason", r))
                .transpose()?
                .flatten(),
        ));
    }
    if let Some(waiting) = &patch.waiting_on {
        sets.push("waiting_on = ?");
        vals.push(Box::new(
            waiting
                .as_deref()
                .map(|w| clean_block_text("waiting_on", w))
                .transpose()?
                .flatten(),
        ));
    }
    if let Some(long) = patch.long_horizon {
        sets.push("long_horizon = ?");
        vals.push(Box::new(long as i64));
    }
    if let Some(parent) = &patch.parent_task_id {
        sets.push("parent_task_id = (SELECT id FROM tasks WHERE id = ? OR display_id = ?)");
        vals.push(Box::new(parent.clone()));
        vals.push(Box::new(parent.clone()));
    }

    let mut sql = format!("UPDATE tasks SET {} WHERE id = ?", sets.join(", "));
    vals.push(Box::new(current.id.clone()));
    if let Some(expected) = expected_status {
        sql.push_str(" AND status = ?");
        vals.push(Box::new(expected.to_string()));
    }

    let param_refs: Vec<&dyn rusqlite::types::ToSql> = vals.iter().map(|b| b.as_ref()).collect();
    let affected = conn.execute(&sql, param_refs.as_slice())?;

    if affected == 0 {
        match expected_status {
            Some(expected) => {
                hq_core::refuse!(
                    "task {id} was not in expected status '{expected}' (claim conflict)"
                )
            }
            None => anyhow::bail!("task {id} not found"),
        }
    }

    if let Some(tags) = &patch.tags {
        set_tags(conn, &current.id, tags)?;
    }
    if let Some(assignees) = &patch.assignees {
        set_assignees(conn, &current.id, assignees)?;
    }
    if !patch.add_tags.is_empty() || !patch.remove_tags.is_empty() {
        let tags = merged(&current.tags, &patch.add_tags, &patch.remove_tags, |t| {
            t.to_string()
        });
        set_tags(conn, &current.id, &tags)?;
    }
    if !patch.add_assignees.is_empty() || !patch.remove_assignees.is_empty() {
        let clean = |a: &str| super::leases::clean_label(a);
        let assignees = merged(
            &current.assignees,
            &patch.add_assignees,
            &patch.remove_assignees,
            clean,
        );
        set_assignees(conn, &current.id, &assignees)?;
    }
    if let Some(status) = patch.status.as_deref().filter(|s| *s != current.status) {
        record_transition(conn, &current.id, &current.status, status, ctx)?;
        track_blocked(conn, &current.id, &current.status, status, patch)?;
        if status != STATUS_COMPLETE {
            surface(conn, &current.id)?;
        }
    }
    if let Some(verification::Completion::Owner { tier }) = completion {
        verification::record_owner_completion(
            conn,
            &current.id,
            tier,
            ctx.actor.unwrap_or(WEB_ACTOR),
        )?;
    }

    let updated = get_task(conn, &current.id)?
        .ok_or_else(|| anyhow::anyhow!("task {id} vanished after update"))?;
    if updated.status != current.status {
        super::rollup::after_child_status(conn, &updated, &current.status)?;
    }
    Ok(updated)
}

/// Keeps the blocked bookkeeping in step with the status: `blocked_since` stamps the move
/// in, and the reason and the waiting-on clear when the task leaves blocked, unless this
/// same write sets them.
fn track_blocked(
    conn: &Connection,
    id: &str,
    from: &str,
    to: &str,
    patch: &TaskPatch,
) -> Result<()> {
    if to == STATUS_BLOCKED {
        conn.execute(
            "UPDATE tasks SET blocked_since = datetime('now') WHERE id = ?1",
            params![id],
        )?;
    } else if from == STATUS_BLOCKED {
        conn.execute(
            "UPDATE tasks SET blocked_since = NULL WHERE id = ?1",
            params![id],
        )?;
        if patch.blocked_reason.is_none() {
            conn.execute(
                "UPDATE tasks SET blocked_reason = NULL WHERE id = ?1",
                params![id],
            )?;
        }
        if patch.waiting_on.is_none() {
            conn.execute(
                "UPDATE tasks SET waiting_on = NULL WHERE id = ?1",
                params![id],
            )?;
        }
    }
    Ok(())
}
