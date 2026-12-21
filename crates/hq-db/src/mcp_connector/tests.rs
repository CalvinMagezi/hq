use super::*;
use crate::Database;

const NOW: i64 = 1_800_000_000;
const CLIENT: &str = "https://claude.ai/oauth/mcp-oauth-client-metadata";
const REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";
const RESOURCE: &str = "https://hq.example.com/mcp";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const BINDER: &str = "browser-cookie";

fn new_request() -> NewRequest<'static> {
    NewRequest {
        client_id: CLIENT,
        client_name: "Claude",
        redirect_uri: REDIRECT,
        state: Some("xyz"),
        code_challenge: CHALLENGE,
        resource: RESOURCE,
        scope: "hq offline_access",
    }
}

fn exchange(code: &str) -> CodeExchange<'_> {
    CodeExchange {
        code,
        client_id: CLIENT,
        redirect_uri: REDIRECT,
        challenge: CHALLENGE,
        resource: Some(RESOURCE),
    }
}

/// Stores a request while armed, returning its id.
fn pending(c: &Connection) -> String {
    match create_request(c, &new_request(), BINDER, NOW).unwrap() {
        Pending::Created(id) => id,
        other => panic!("not stored: {other:?}"),
    }
}

/// A request approved with `scope`, returning its code.
fn approved(c: &Connection, scope: GrantScope) -> String {
    arm(c, NOW + 600).unwrap();
    let id = pending(c);
    match approve_request(c, &id, BINDER, scope, "Claude", NOW).unwrap() {
        Approval::Issued { code, .. } => code,
        other => panic!("not approved: {other:?}"),
    }
}

fn connected(c: &Connection) -> TokenPair {
    let code = approved(c, GrantScope::Full);
    redeem_code(c, &exchange(&code), NOW).unwrap().unwrap()
}

#[test]
fn the_arming_window_opens_closes_and_expires() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        assert_eq!(armed_until(c, NOW)?, None);
        arm(c, NOW + 600)?;
        assert_eq!(armed_until(c, NOW)?, Some(NOW + 600));
        assert_eq!(armed_until(c, NOW + 600)?, None, "closed at the deadline");
        arm(c, NOW + 60)?;
        disarm(c)?;
        assert_eq!(armed_until(c, NOW)?, None);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_request_needs_the_window_is_decided_once_and_expires() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        assert_eq!(
            create_request(c, &new_request(), BINDER, NOW)?,
            Pending::NotArmed
        );
        arm(c, NOW + 600)?;
        let id = pending(c);
        let req = get_request(c, &id, BINDER, NOW)?.unwrap();
        assert_eq!(req.state.as_deref(), Some("xyz"));
        assert_eq!((req.created_at, req.armed_until), (NOW, NOW + 600));
        assert!(deny_request(c, &id, BINDER, NOW)?.is_some());
        assert!(deny_request(c, &id, BINDER, NOW)?.is_none(), "taken twice");

        let late = pending(c);
        assert!(get_request(c, &late, BINDER, NOW + REQUEST_TTL_SECS)?.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn only_the_browser_that_started_a_request_can_see_or_decide_it() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        arm(c, NOW + 600)?;
        let id = pending(c);
        assert!(get_request(c, &id, "another-browser", NOW)?.is_none());
        assert!(deny_request(c, &id, "another-browser", NOW)?.is_none());
        assert_eq!(
            approve_request(c, &id, "another-browser", GrantScope::Full, "x", NOW)?,
            Approval::Gone
        );
        assert!(
            get_request(c, &id, BINDER, NOW)?.is_some(),
            "still there for its owner"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_request_from_an_earlier_window_cannot_be_approved() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        arm(c, NOW + 600)?;
        let stale = pending(c);
        close_window(c)?;
        assert!(
            get_request(c, &stale, BINDER, NOW)?.is_none(),
            "closing drops pending requests"
        );
        arm(c, NOW + 600)?;
        let id = pending(c);
        arm(c, NOW + 900)?;
        assert_eq!(
            approve_request(c, &id, BINDER, GrantScope::Full, "x", NOW)?,
            Approval::Gone,
            "re-arming starts a new window"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_open_window_takes_a_bounded_number_of_requests() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        arm(c, NOW + 600)?;
        for _ in 0..MAX_PENDING_REQUESTS {
            pending(c);
        }
        assert_eq!(
            create_request(c, &new_request(), BINDER, NOW)?,
            Pending::Full
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_code_becomes_tokens_for_the_grant_scope_chosen() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let code = approved(c, GrantScope::Tasks);
        assert!(code.starts_with(CODE_PREFIX));
        let pair = redeem_code(c, &exchange(&code), NOW)?.unwrap();
        assert!(pair.access_token.starts_with(ACCESS_PREFIX));
        assert!(pair.refresh_token.starts_with(REFRESH_PREFIX));
        assert_eq!(pair.expires_in, ACCESS_TTL_SECS);
        assert_eq!(pair.scope, "hq offline_access");
        let access = grant_for_access_token(c, &pair.access_token, NOW)?.unwrap();
        assert_eq!(access.grant_scope, GrantScope::Tasks);
        assert_eq!(access.grant_id, pair.grant_id);
        assert!(grant_for_access_token(c, &pair.refresh_token, NOW)?.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_code_is_refused_on_any_mismatch_and_spent_by_the_attempt() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let mismatches: [fn(CodeExchange) -> CodeExchange; 4] = [
            |e| CodeExchange {
                client_id: "https://evil.example/cimd",
                ..e
            },
            |e| CodeExchange {
                redirect_uri: "https://evil.example/cb",
                ..e
            },
            |e| CodeExchange {
                challenge: "wrong",
                ..e
            },
            |e| CodeExchange {
                resource: Some("https://other.example.com/mcp"),
                ..e
            },
        ];
        for bend in mismatches {
            let code = approved(c, GrantScope::Full);
            assert!(redeem_code(c, &bend(exchange(&code)), NOW)?.is_none());
            assert!(
                redeem_code(c, &exchange(&code), NOW)?.is_none(),
                "a failed attempt spends the code"
            );
        }
        let code = approved(c, GrantScope::Full);
        let no_resource = CodeExchange {
            resource: None,
            ..exchange(&code)
        };
        assert!(redeem_code(c, &no_resource, NOW)?.is_some());
        let late = approved(c, GrantScope::Full);
        assert!(redeem_code(c, &exchange(&late), NOW + CODE_TTL_SECS)?.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_reused_code_revokes_the_grant_it_produced() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let code = approved(c, GrantScope::Full);
        let pair = redeem_code(c, &exchange(&code), NOW)?.unwrap();
        assert!(redeem_code(c, &exchange(&code), NOW + 5)?.is_none());
        assert!(grant_for_access_token(c, &pair.access_token, NOW + 5)?.is_none());
        let grants = list_grants(c, true, NOW)?;
        assert_eq!(
            grants[0].revoked_reason.as_deref(),
            Some("authorization code used twice")
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn refresh_rotates_and_the_old_token_dies() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let first = connected(c);
        let Refresh::Issued(second) =
            refresh(c, &first.refresh_token, CLIENT, Some(RESOURCE), NOW + 10)?
        else {
            panic!("refresh refused");
        };
        assert_ne!(second.refresh_token, first.refresh_token);
        assert_eq!(second.grant_id, first.grant_id);
        assert!(grant_for_access_token(c, &second.access_token, NOW + 10)?.is_some());
        assert!(grant_for_access_token(c, &first.access_token, NOW + 10)?.is_some());
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_refresh_whose_reply_was_lost_works_once_more_and_the_connection_carries_on() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let first = connected(c);
        let Refresh::Issued(lost) = refresh(c, &first.refresh_token, CLIENT, None, NOW)? else {
            panic!("refresh refused");
        };
        // The client never saw `lost`. Five minutes later it asks again with the token it has.
        let retry = NOW + 5 * 60;
        let Refresh::Issued(kept) = refresh(c, &first.refresh_token, CLIENT, None, retry)? else {
            panic!("the retry of a lost reply was refused");
        };
        assert_ne!(kept.refresh_token, lost.refresh_token);
        assert!(grant_for_access_token(c, &kept.access_token, retry)?.is_some());
        // Once only: a third ask inside the window is refused, and the grant lives on.
        assert_eq!(
            refresh(c, &first.refresh_token, CLIENT, None, retry + 1)?,
            Refresh::Refused
        );
        assert!(grant_for_access_token(c, &kept.access_token, retry + 1)?.is_some());
        assert!(matches!(
            refresh(c, &kept.refresh_token, CLIENT, None, retry + 2)?,
            Refresh::Issued(_)
        ));
        // A retry names the same client and resource as the first ask, or it gets nothing.
        let Refresh::Issued(next) = refresh(c, &kept.refresh_token, CLIENT, None, retry + 3)?
        else {
            panic!("a fresh token is refused");
        };
        assert_eq!(
            refresh(
                c,
                &kept.refresh_token,
                "https://evil.example/c",
                None,
                retry + 4
            )?,
            Refresh::Refused
        );
        assert!(grant_for_access_token(c, &next.access_token, retry + 5)?.is_some());
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_connection_lasts_past_every_old_time_limit() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let mut pair = connected(c);
        let day = 24 * 60 * 60;
        // 400 days with nothing happening, then it still refreshes and still works, and again.
        let mut now = NOW;
        for _ in 0..3 {
            now += 400 * day;
            purge_expired(c, now)?;
            let Refresh::Issued(next) = refresh(c, &pair.refresh_token, CLIENT, None, now)? else {
                panic!("the connection lapsed after {} days", (now - NOW) / day);
            };
            assert!(grant_for_access_token(c, &next.access_token, now)?.is_some());
            pair = next;
        }
        assert_eq!(list_grants(c, false, now)?.len(), 1);
        // Only the owner ends it, and then it ends at once.
        assert!(revoke_grant(c, &pair.grant_id, "owner", now)?);
        assert!(grant_for_access_token(c, &pair.access_token, now)?.is_none());
        assert_eq!(
            refresh(c, &pair.refresh_token, CLIENT, None, now)?,
            Refresh::Refused
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn clearing_out_old_rows_never_drops_a_connection() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let first = connected(c);
        let Refresh::Issued(second) = refresh(c, &first.refresh_token, CLIENT, None, NOW)? else {
            panic!("refresh refused");
        };
        let later = NOW + SPENT_REFRESH_KEEP_SECS + REUSE_GRACE_SECS + 1;
        purge_expired(c, later)?;
        assert!(matches!(
            refresh(c, &second.refresh_token, CLIENT, None, later)?,
            Refresh::Issued(_)
        ));
        // A refresh token made before tokens were signed is a row; a spent one is forgotten and
        // an unspent one stays however old.
        let live = grant_row(c, "legacy-live", "hqr_old_live", NEVER, None)?;
        let spent = grant_row(c, "legacy-spent", "hqr_old_spent", NOW, Some(NOW))?;
        purge_expired(c, later)?;
        let rows: Vec<String> = c
            .prepare("SELECT token_hash FROM mcp_oauth_tokens WHERE kind = 'refresh'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(rows, [live]);
        assert!(!rows.contains(&spent));
        Ok(())
    })
    .unwrap();
}

/// A grant and one legacy (stored, random) refresh token for it; returns the token's hash.
fn grant_row(
    c: &Connection,
    id: &str,
    token: &str,
    expires: i64,
    rotated: Option<i64>,
) -> Result<String> {
    c.execute(
        "INSERT INTO mcp_oauth_grants (id, client_id, client_name, label, grant_scope, scope,
            resource, created_at, expires_at)
         VALUES (?1, ?2, 'Claude', 'Claude', 'full', 'mcp', ?3, ?4, ?5)",
        params![id, CLIENT, RESOURCE, NOW, NEVER],
    )?;
    c.execute(
        "INSERT INTO mcp_oauth_tokens (token_hash, grant_id, kind, expires_at, rotated_at)
         VALUES (?1, ?2, 'refresh', ?3, ?4)",
        params![hash(token), id, expires, rotated],
    )?;
    Ok(hash(token))
}

#[test]
fn a_hub_that_took_over_from_an_older_copy_accepts_the_newest_refresh_token() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let first = connected(c);
        // The warm copy is taken here: the grant is at counter 1.
        let (counter, at): (i64, i64) = c.query_row(
            "SELECT refresh_counter, refresh_at FROM mcp_oauth_grants WHERE id = ?1",
            params![first.grant_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // The client carries on on the old hub: three refreshes the copy never saw.
        let mut pair = first.clone();
        for step in 1..=3 {
            let Refresh::Issued(next) =
                refresh(c, &pair.refresh_token, CLIENT, None, NOW + step * 3600)?
            else {
                panic!("refresh refused");
            };
            pair = next;
        }
        // The old hub is gone. The new one has the copy: counter 1, the key, nothing newer.
        c.execute(
            "UPDATE mcp_oauth_grants SET refresh_counter = ?2, refresh_at = ?3 WHERE id = ?1",
            params![first.grant_id, counter, at],
        )?;
        c.execute("DELETE FROM mcp_oauth_tokens", [])?;
        let now = NOW + 3 * 3600 + 60;
        let Refresh::Issued(after) = refresh(c, &pair.refresh_token, CLIENT, None, now)? else {
            panic!("the connection did not survive the move");
        };
        assert!(grant_for_access_token(c, &after.access_token, now)?.is_some());
        // The old token of the same chain is now a copy and ends the grant, as anywhere.
        assert!(matches!(
            refresh(
                c,
                &first.refresh_token,
                CLIENT,
                None,
                now + REUSE_GRACE_SECS + 1
            )?,
            Refresh::Reused { .. }
        ));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_refresh_token_nobody_signed_is_refused() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let one = connected(c);
        let other = connected(c);
        // The token of one grant carried over to another, a counter moved up, a tag cut short.
        let (head, tag) = one.refresh_token.rsplit_once('.').unwrap();
        let (id, _) = head.rsplit_once('.').unwrap();
        for forged in [
            one.refresh_token.replace(&one.grant_id, &other.grant_id),
            format!("{id}.9.{tag}"),
            format!("{head}.{}", &tag[..tag.len() - 2]),
            format!("{head}."),
            format!("hqr_grant-nothere.1.{tag}"),
        ] {
            assert_eq!(
                refresh(c, &forged, CLIENT, None, NOW)?,
                Refresh::Refused,
                "{forged}"
            );
        }
        // None of that hurt either connection.
        assert!(matches!(
            refresh(c, &one.refresh_token, CLIENT, None, NOW)?,
            Refresh::Issued(_)
        ));
        assert!(matches!(
            refresh(c, &other.refresh_token, CLIENT, None, NOW)?,
            Refresh::Issued(_)
        ));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_refresh_token_made_before_signing_is_spent_once_and_answered_with_a_signed_one() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        grant_row(c, "grant-legacy", "hqr_legacy_secret", NEVER, None)?;
        let Refresh::Issued(pair) = refresh(c, "hqr_legacy_secret", CLIENT, None, NOW)? else {
            panic!("a connection made before the change was refused");
        };
        assert!(pair.refresh_token.starts_with("hqr_grant-legacy."));
        assert!(grant_for_access_token(c, &pair.access_token, NOW)?.is_some());
        assert!(matches!(
            refresh(c, &pair.refresh_token, CLIENT, None, NOW + 10)?,
            Refresh::Issued(_)
        ));
        // The old token is spent: a copy of it a while later ends the grant.
        assert!(matches!(
            refresh(
                c,
                "hqr_legacy_secret",
                CLIENT,
                None,
                NOW + REUSE_GRACE_SECS + 20
            )?,
            Refresh::Reused { .. }
        ));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_client_can_revoke_with_its_refresh_token_and_only_its_own() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let one = connected(c);
        let two = connected(c);
        let forged = one.refresh_token.replace(&one.grant_id, &two.grant_id);
        assert!(!revoke_token(c, &forged, NOW)?);
        assert!(grant_for_access_token(c, &two.access_token, NOW)?.is_some());
        assert!(revoke_token(c, &one.refresh_token, NOW)?);
        assert_eq!(
            refresh(c, &one.refresh_token, CLIENT, None, NOW)?,
            Refresh::Refused
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_refresh_token_replayed_after_the_grace_revokes_the_grant() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let first = connected(c);
        let Refresh::Issued(second) = refresh(c, &first.refresh_token, CLIENT, None, NOW)? else {
            panic!("refresh refused");
        };
        let later = NOW + REUSE_GRACE_SECS + 1;
        assert_eq!(
            refresh(c, &first.refresh_token, CLIENT, None, later)?,
            Refresh::Reused {
                grant_id: first.grant_id.clone()
            }
        );
        assert!(grant_for_access_token(c, &second.access_token, later)?.is_none());
        assert_eq!(
            refresh(c, &second.refresh_token, CLIENT, None, later)?,
            Refresh::Refused
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn refresh_is_refused_for_the_wrong_client_resource_or_an_unknown_token() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let pair = connected(c);
        let rt = &pair.refresh_token;
        assert_eq!(
            refresh(c, rt, "https://evil.example/c", None, NOW)?,
            Refresh::Refused
        );
        assert_eq!(
            refresh(c, rt, CLIENT, Some("https://other.example.com/mcp"), NOW)?,
            Refresh::Refused
        );
        assert_eq!(
            refresh(c, "hqr_unknown", CLIENT, None, NOW)?,
            Refresh::Refused
        );
        assert!(matches!(
            refresh(c, rt, CLIENT, None, NOW)?,
            Refresh::Issued(_)
        ));
        Ok(())
    })
    .unwrap();
}

#[test]
fn access_tokens_expire_and_die_with_their_grant() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let pair = connected(c);
        assert!(grant_for_access_token(c, &pair.access_token, NOW + ACCESS_TTL_SECS)?.is_none());
        let other = connected(c);
        assert!(revoke_grant(c, &other.grant_id, "owner", NOW)?);
        assert!(
            !revoke_grant(c, &other.grant_id, "owner", NOW)?,
            "already revoked"
        );
        assert!(grant_for_access_token(c, &other.access_token, NOW)?.is_none());
        assert_eq!(
            refresh(c, &other.refresh_token, CLIENT, None, NOW)?,
            Refresh::Refused
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn revoking_by_token_or_all_at_once_ends_grants_and_disarms() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let a = connected(c);
        assert!(revoke_token(c, &a.refresh_token, NOW)?);
        assert!(!revoke_token(c, "hqo_unknown", NOW)?);
        assert!(grant_for_access_token(c, &a.access_token, NOW)?.is_none());

        let (b, d) = (connected(c), connected(c));
        let unexchanged = approved(c, GrantScope::Full);
        arm(c, NOW + 600)?;
        let waiting = pending(c);
        assert_eq!(revoke_all(c, "kill switch", NOW)?, 2);
        assert!(
            redeem_code(c, &exchange(&unexchanged), NOW)?.is_none(),
            "an approved code not yet exchanged dies with the switch"
        );
        assert!(get_request(c, &waiting, BINDER, NOW)?.is_none());
        assert_eq!(armed_until(c, NOW)?, None);
        for pair in [b, d] {
            assert!(grant_for_access_token(c, &pair.access_token, NOW)?.is_none());
        }
        assert!(list_grants(c, false, NOW)?.is_empty());
        assert_eq!(list_grants(c, true, NOW)?.len(), 3);
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_approval_needs_the_window_and_closes_it() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        arm(c, NOW + 600)?;
        let (first, second) = (pending(c), pending(c));
        disarm(c)?;
        assert_eq!(
            approve_request(c, &first, BINDER, GrantScope::Full, "x", NOW)?,
            Approval::NotArmed
        );
        arm(c, NOW + 600)?;
        assert!(matches!(
            approve_request(c, &first, BINDER, GrantScope::Full, "x", NOW)?,
            Approval::Issued { .. }
        ));
        assert_eq!(
            approve_request(c, &second, BINDER, GrantScope::Full, "x", NOW)?,
            Approval::NotArmed,
            "one arming admits one client"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_grant_stays_listed_as_live_until_it_is_ended() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        connected(c);
        let later = NOW + 1000 * 24 * 60 * 60;
        assert_eq!(list_grants(c, false, NOW)?.len(), 1);
        assert_eq!(list_grants(c, false, later)?.len(), 1);
        assert_eq!(revoke_all(c, "off", later)?, 1);
        assert!(list_grants(c, false, later)?.is_empty());
        assert_eq!(list_grants(c, true, later)?.len(), 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn only_hashes_are_stored() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let pair = connected(c);
        let stored: Vec<String> = c
            .prepare("SELECT token_hash FROM mcp_oauth_tokens")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // The refresh token is signed, not stored: only the access token has a row.
        assert_eq!(stored, [hash(&pair.access_token)]);
        assert!(!stored.contains(&pair.access_token));
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_call_log_counts_per_grant_and_lists_newest_first() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        record_call(c, "grant-a", "vault_search", "ok", "h1", NOW)?;
        record_call(c, "grant-a", "task_create", "ok", "h2", NOW + 30)?;
        record_call(c, "grant-b", "vault_read", "refused", "h3", NOW + 40)?;
        assert_eq!(calls_since(c, "grant-a", NOW)?, 2);
        assert_eq!(calls_since(c, "grant-a", NOW + 1)?, 1);
        let all = recent_calls(c, None, 10)?;
        assert_eq!(all[0].tool, "vault_read");
        let mine = recent_calls(c, Some("grant-a"), 10)?;
        assert_eq!(mine.len(), 2);
        assert_eq!(mine[0].tool, "task_create");
        record_call(
            c,
            "grant-b",
            "vault_read",
            "ok",
            "h4",
            NOW + 30 + AUDIT_RETENTION_SECS,
        )?;
        let left = recent_calls(c, None, 10)?;
        assert_eq!(left.len(), 2, "a write drops what aged out: {left:?}");
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_registry_keeps_a_secret_only_as_a_hash_and_removal_revokes_its_grants() {
    use super::clients::*;
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let uris = vec!["https://app.example.com/cb".to_string()];
        let added = add_client(c, "  Example  ", &uris, true, NOW)?;
        let secret = added.client_secret.clone().unwrap();
        assert!(added.client_id.starts_with(CLIENT_ID_PREFIX));
        assert_eq!(added.name, "Example");
        let listed = list_clients(c)?;
        assert_eq!(listed.len(), 1);
        assert!(listed[0].has_secret);
        let stored: String = c.query_row("SELECT secret_hash FROM mcp_oauth_clients", [], |r| {
            r.get(0)
        })?;
        assert_ne!(stored, secret);
        assert_eq!(
            check_secret(c, &added.client_id, Some(&secret))?,
            Some(SecretCheck::Accepted)
        );
        assert_eq!(
            check_secret(c, &added.client_id, Some("hqs_other"))?,
            Some(SecretCheck::Refused)
        );
        assert_eq!(
            check_secret(c, &added.client_id, None)?,
            Some(SecretCheck::Refused)
        );
        assert_eq!(check_secret(c, "hqclient_none", None)?, None);
        let open = add_client(c, "Open", &uris, false, NOW)?;
        assert_eq!(
            check_secret(c, &open.client_id, None)?,
            Some(SecretCheck::NotRequired)
        );

        // A grant held by the first client ends with it; the other client's does not.
        for (id, client) in [("g1", &added.client_id), ("g2", &open.client_id)] {
            c.execute(
                "INSERT INTO mcp_oauth_grants (id, client_id, client_name, label, grant_scope,
                    scope, resource, created_at, expires_at)
                 VALUES (?1, ?2, 'n', 'l', 'read_only', 'hq', ?3, ?4, ?5)",
                params![id, client, RESOURCE, NOW, NOW + 1000],
            )?;
        }
        assert!(remove_client(c, &added.client_id, NOW + 1)?);
        assert!(!remove_client(c, &added.client_id, NOW + 1)?);
        let live: Vec<String> = list_grants(c, false, NOW + 2)?
            .into_iter()
            .map(|g| g.id)
            .collect();
        assert_eq!(live, vec!["g2".to_string()]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn redirect_uris_must_be_exact_and_safe() {
    use super::clients::valid_redirect_uri as ok;
    assert!(ok("https://app.example.com/cb"));
    assert!(ok("http://localhost:3000/cb"));
    for bad in [
        "http://app.example.com/cb",
        "https://*.example.com/cb",
        "https://app.example.com/cb#x",
        "https://u:p@app.example.com/cb",
        "app.example.com/cb",
        "javascript:alert(1)",
    ] {
        assert!(!ok(bad), "{bad}");
    }
}
