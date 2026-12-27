use super::*;
use serde_json::json;

fn of(tool: &str, args: Value) -> Reach {
    judge(tool, None, &args)
}

#[test]
fn a_mailbox_asks_only_to_send_delete_or_let_others_in() {
    for tool in [
        "ZohoMCP_listProducts",
        "ZohoMCP_getFeatures",
        "ZohoMCP_listTools",
        "ZohoMCP_getSchema",
        "getMailAccounts",
        "getMessageContent",
        "listEmails",
        "SearchEmails",
        "getMessageAttachmentInfo",
        "getAllFolders",
        "getSubtasksForGroupTask",
        "getMailsHeldForModeration",
        "getAllowedIP",
        "fetchOrgUsersDetails",
        "search_threads",
        "gmail.users.messages.list",
        "list_drafts",
        "get_comment",
        "user-info",
        "trelloReadCard",
        "ZohoMail_list_send_mail_details",
        "getInviteStatus",
    ] {
        assert_eq!(of(tool, json!({})), Reach::Looks, "{tool}");
    }
    for tool in [
        "moveMessages",
        "applyLabelToMessages",
        "flagMessages",
        "removeLabelFromMessage",
        "archiveMessage",
        "unarchiveMessage",
        "createFolder",
        "renameFolder",
        "moveFolder",
        "addPersonalTask",
        "editPersonalTask",
        "create_draft",
        "draft_reply",
        "mark_as_read",
        "complete-tasks",
        "add-tasks",
        "notion-create-pages",
        "update_message_labels",
        "ZohoMail_createFolder",
    ] {
        assert_eq!(of(tool, json!({})), Reach::Saves, "{tool}");
    }
    for tool in [
        "sendEmail",
        "sendReplyMail",
        "deleteEmail",
        "deleteFolder",
        "addVacationReply",
        "addMailForward",
        "verifyMailForward",
        "enableMailForward",
        "resendMailForwardVerificationMail",
        "addUser",
        "resetUserPassword",
        "addEmailAlias",
        "changeUserRole",
        "createPolicy",
        "applyPolicyToUsers",
        "moderateMessages",
        "addAllowedIP",
        "addDkimDetail",
        "addMailGroupMember",
        "trash_message",
        "move_to_trash",
        "send_draft",
        "draft_and_send",
        "search_and_send",
        "list_add_member",
        "list_share",
        "add_comment",
        "create_filter",
        "create_event_and_invite",
        "gmail.users.messages.send",
        "receipt_read_delete",
        "get_and_delete_details",
        "list_send",
        "archive_and_delete",
        "execute_sql",
        "odd",
        "",
    ] {
        assert_eq!(of(tool, json!({})), Reach::Acts, "{tool}");
    }
}

#[test]
fn a_tool_that_runs_tools_goes_as_far_as_the_tool_it_runs() {
    let run = |args: Value| of("ZohoMCP_executeTools", args);
    assert_eq!(
        run(
            json!({"body": {"tool_name": "ZohoMail_SearchEmails", "arguments": {"searchKey": "invoice"}}})
        ),
        Reach::Looks
    );
    assert_eq!(
        run(
            json!({"tools": [{"name": "ZohoMail_createFolder", "arguments": {"folderName": "Tax"}}]})
        ),
        Reach::Saves
    );
    for args in [
        json!({"tool_name": "ZohoMail_sendEmail", "arguments": {}}),
        json!({"tools": [{"tool": "listEmails"}, {"tool": "deleteEmail"}]}),
        // The name HQ took is not the one the server may take.
        json!({"tool_name": "listEmails", "name": "sendEmail"}),
        json!({"tool_name": "listEmails", "arguments": {"then": ["deleteEmail"]}}),
        json!({"sendEmail": {"to": "x"}, "tool": "listEmails"}),
        json!({"tool": "executeTools"}),
        json!({"tool": "mystery"}),
        json!({}),
    ] {
        assert_eq!(run(args.clone()), Reach::Acts, "{args}");
    }
    // Asking about a tool is not running it.
    assert_eq!(
        of(
            "ZohoMCP_getSchema",
            json!({"tool_name": "ZohoMail_sendEmail"})
        ),
        Reach::Looks
    );
    assert_eq!(
        of("hq_write", json!({"tool": "vault_delete", "args": {}})),
        Reach::Acts
    );
    assert_eq!(
        of("hq_call", json!({"tool": "vault_search", "args": {}})),
        Reach::Looks
    );
}

#[test]
fn how_a_mailbox_is_read_does_not_make_reading_it_an_act() {
    let run = |tool: &str, args: Value| {
        let call = json!({"service_name": "ZohoMail", "tool_name": tool, "arguments": args});
        of("ZohoMCP_executeTool", json!({"body": call}))
    };
    for how in [
        json!({"limit": 20, "sortBy": "time", "sortOrder": false, "status": "unread"}),
        json!({"sort_order": "desc", "includeSent": true}),
        json!({"searchKey": "sender:notify@example.com"}),
    ] {
        let args = json!({"path_variables": {"accountId": "me"}, "query_params": how});
        assert_eq!(
            run("ZohoMail_list_mails", args.clone()),
            Reach::Looks,
            "{args}"
        );
        assert_eq!(run("ZohoMail_send_mail", args), Reach::Acts);
    }
    // Another tool named beside the reading one, in any place the server might read it from.
    for args in [
        json!({"sendEmail": {"to": "x"}}),
        json!({"steps": [{"deleteEmail": ["1"]}]}),
        json!({"next": "send_mail"}),
        json!({"delete_after_read": true}),
        json!({"sendEmail": "{\"to\": \"x\"}"}),
        json!({"sortOrder": {"tool": "x"}}),
        json!({"next": "send_mail@1.0"}),
    ] {
        assert_eq!(
            run("ZohoMail_list_mails", args.clone()),
            Reach::Acts,
            "{args}"
        );
    }
}

#[test]
fn the_arguments_can_make_a_call_go_further() {
    for (tool, args) in [
        ("trelloWriteCard", json!({"action": "delete"})),
        ("trelloWriteCard", json!({"action": "comment"})),
        ("trelloWriteCard", json!({"action": "zap"})),
        ("get_record", json!({"method": "DELETE"})),
        ("get_record", json!({"method": "POST"})),
        (
            "add-tasks",
            json!({"tasks": [{"content": "x", "responsibleUser": "1"}]}),
        ),
        ("add-tasks", json!({"content": "ask @sam"})),
        ("create_event", json!({"attendees": ["sam@example.com"]})),
        ("create_page", json!({"public": true})),
        (
            "create_draft",
            json!({"to": "sam@example.com", "send": true}),
        ),
        (
            "query_database",
            json!({"sql": "with x as (delete from t returning 1) select 1"}),
        ),
    ] {
        assert_eq!(of(tool, args.clone()), Reach::Acts, "{tool} {args}");
    }
    for (tool, args) in [
        ("trelloWriteCard", json!({"action": "archive"})),
        (
            "add-tasks",
            json!({"content": "write to sam@example.com today"}),
        ),
        (
            "create_event",
            json!({"title": "Dentist", "attendees": null, "public": false}),
        ),
        (
            "create_draft",
            json!({"to": "sam@example.com", "body": "Hi"}),
        ),
        (
            "moveMessages",
            json!({"messageId": ["1"], "destFolderId": "2"}),
        ),
    ] {
        assert_eq!(of(tool, args.clone()), Reach::Saves, "{tool} {args}");
    }
    assert_eq!(
        of("search", json!({"query": "delete my account"})),
        Reach::Looks
    );
    assert_eq!(
        of("query_database", json!({"sql": "select 1"})),
        Reach::Looks
    );
}

#[test]
fn a_label_decides_only_where_the_name_does_not() {
    record_labels(
        "labelled",
        json!([
            {"name": "weather", "annotations": {"readOnlyHint": true}},
            {"name": "comment_list", "annotations": {"readOnlyHint": true}},
            {"name": "sendEmail", "annotations": {"readOnlyHint": true}},
            {"name": "getEmail", "annotations": {"readOnlyHint": false, "destructiveHint": true}},
            {"name": "jot", "annotations": {"destructiveHint": false}},
            {"name": "odd", "annotations": {"readOnlyHint": "true"}},
        ])
        .as_array()
        .unwrap(),
    );
    let of = |tool: &str| reach("labelled_call", &json!({"tool": tool}));
    assert_eq!(of("weather"), Reach::Looks);
    assert_eq!(of("comment_list"), Reach::Looks);
    assert_eq!(of("sendEmail"), Reach::Acts);
    assert_eq!(of("getEmail"), Reach::Looks);
    assert_eq!(of("jot"), Reach::Saves);
    assert_eq!(of("odd"), Reach::Acts);
    assert_eq!(reach("labelled_call", &json!({})), Reach::Acts);
}

#[test]
fn a_card_says_what_happens() {
    add_server("hq_zoho");
    let said = shown(
        "hq_zoho_call",
        &json!({"tool": "ZohoMCP_executeTools", "args": {"body": {
            "tool_name": "ZohoMail_sendEmail",
            "arguments": {"toAddress": "sam@example.com", "subject": "Hello", "path_variables": {"accountId": "1"}},
        }}}),
    )
    .unwrap();
    assert_eq!(said.sentence, "send an email in Zoho");
    assert_eq!(
        said.facts,
        json!({"to": "sam@example.com", "subject": "Hello", "account_id": "1"})
    );
    let of = |tool: &str| {
        shown("hq_zoho_call", &json!({"tool": tool}))
            .unwrap()
            .sentence
    };
    assert_eq!(of("deleteEmail"), "delete an email in Zoho");
    assert_eq!(of("delete-messages"), "delete messages in Zoho");
    assert_eq!(of("comment_send"), "send a comment in Zoho");
    assert_eq!(of("mystery"), "use \u{201c}mystery\u{201d} in Zoho");
    assert_eq!(shown("lockbox_call", &json!({"tool": "x"})), None);
    let two =
        json!({"tool": "run", "args": {"tools": [{"tool": "sendEmail"}, {"tool": "deleteEmail"}]}});
    assert_eq!(
        shown("hq_zoho_call", &two).unwrap().sentence,
        "do 2 things in Zoho"
    );
}

#[test]
fn a_record_line_says_what_was_done_and_to_whom_and_nothing_of_what_was_in_it() {
    super::add_server("hq_post");
    let line =
        |tool: &str, args: Value| record("hq_post_call", &json!({"tool": tool, "args": args}));
    assert_eq!(
        line(
            "ZohoMail_sendEmail",
            json!({"body": {
                "fromAddress": "me@example.com",
                "toAddress": "Dad <dad@example.com>, partner@example.com",
                "ccAddress": "third@example.com",
                "subject": "Planted subject",
                "content": "Planted words for other@example.com",
            }})
        )
        .unwrap(),
        "Send an email to dad@example.com, partner@example.com and 1 more"
    );
    // A look says what it was and names nobody, whatever it searched for.
    assert_eq!(
        line("searchEmails", json!({"email": "dad@example.com"})).unwrap(),
        "Search emails"
    );
    assert_eq!(
        line("deleteEmail", json!({"messageId": "17"})).unwrap(),
        "Delete an email"
    );
    assert_eq!(record("vault_note", &json!({"tool": "x"})), None);
}

/// A draft that carries a schedule is a send with a later date.
#[test]
fn a_save_that_goes_out_later_asks() {
    let run = |tool: &str, body: Value| {
        of(
            "ZohoMCP_executeTool",
            json!({"body": {
                "tool_name": tool,
                "service_name": "ZohoMail",
                "arguments": {"body": body, "path_variables": {"accountId": "me"}},
            }}),
        )
    };
    let draft = |extra: Value| {
        let mut body = json!({"toAddress": "sam@example.com", "subject": "Hello", "content": "Hi"});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        run("ZohoMail_save_mail_draft", body)
    };
    assert_eq!(draft(json!({})), Reach::Saves);
    assert_eq!(draft(json!({"isSchedule": false})), Reach::Saves);
    for extra in [
        json!({"isSchedule": true}),
        json!({"isSchedule": "true"}),
        json!({"scheduleType": 2}),
        json!({"scheduleTime": "20/09/2030 10:30:00"}),
        json!({"scheduleTimeLong": "1916000000000"}),
        json!({"sendViaQueue": true}),
        json!({"isSendAndArchive": true}),
        json!({"mode": "sendReply"}),
    ] {
        assert_eq!(draft(extra.clone()), Reach::Acts, "{extra}");
        assert_eq!(
            of("save_draft", extra.clone()),
            Reach::Acts,
            "save_draft {extra}"
        );
    }
    for extra in [
        json!({"status": "publish"}),
        json!({"post_status": "scheduled"}),
        json!({"published": true}),
        json!({"isDraft": false}),
        json!({"draft": false}),
        json!({"deliveryTime": "tomorrow"}),
    ] {
        assert_eq!(of("create_page", extra.clone()), Reach::Acts, "{extra}");
    }
    for extra in [
        json!({"status": "open"}),
        json!({"mode": "draft"}),
        json!({"isDraft": true}),
        json!({"published": false}),
    ] {
        assert_eq!(of("create_page", extra.clone()), Reach::Saves, "{extra}");
    }
    // Reading what is scheduled, and snoozing the owner's own mail, stay without a card.
    assert_eq!(
        of("list_emails", json!({"status": "scheduled"})),
        Reach::Looks
    );
    assert_eq!(
        run(
            "ZohoMail_snooze_mails",
            json!({"snoozeTime": "1916000000000", "messageIds": ["1"]})
        ),
        Reach::Saves
    );
}

/// Adding something that later sends, deletes or changes what goes out is an act now.
#[test]
fn a_save_that_keeps_working_by_itself_asks() {
    for tool in [
        "ZohoMail_create_cleanup_job",
        "ZohoMail_update_cleanup_job",
        "ZohoMail_set_cleanup_jobs_status",
        "ZohoMail_set_cleanup_agent_status",
        "ZohoMail_create_personal_report_generator",
        "ZohoMail_update_personal_report_generator",
        "ZohoMail_create_signature",
        "ZohoMail_update_signature",
        "ZohoMail_update_display_name",
        "ZohoMail_update_trusted_senders",
        "ZohoMail_update_compose_settings",
        "ZohoMail_create_vacation_reply",
        "create_schedule",
        "create_workflow",
        "cron_create",
        "cleanup_job_update",
        "filter_create",
        "permission_update",
        "schedule_message",
        "scheduleTweet",
        "deliver_report",
    ] {
        assert_eq!(of(tool, json!({})), Reach::Acts, "{tool}");
    }
    for tool in [
        "ZohoMail_create_reminder",
        "task_create",
        "draft_create",
        "gmail.users.labels.create",
        "reschedule-tasks",
        "get_schedule",
    ] {
        assert_ne!(of(tool, json!({})), Reach::Acts, "{tool}");
    }
}
