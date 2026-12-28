use super::*;
use hq_tool_api::seen_mail;
use serde_json::json;

fn zoho(tool: &str, arguments: Value) -> Value {
    json!({"tool": "ZohoMCP_executeTool", "args": {"body": {
        "tool_name": tool, "service_name": "ZohoMail", "arguments": arguments,
    }}})
}

fn mail(tool: &str, arguments: Value) -> (Mail, String) {
    connected::add_server("hq_zoho");
    let view = of("hq_zoho_call", &zoho(tool, arguments));
    let does = view.does.clone();
    (view.mail.expect("an email"), does)
}

#[test]
fn a_send_is_laid_out_with_every_recipient_and_the_whole_message() {
    let long = "A line of the report.\n".repeat(400);
    let (m, does) = mail(
        "ZohoMail_send_mail",
        json!({"path_variables": {"accountId": "me"}, "body": {
            "fromAddress": "hq@example.com",
            "toAddress": "sam@example.com, \"Doe, Jo\" <jo@example.com>",
            "ccAddress": "ada@example.com",
            "bccAddress": "bo@example.com",
            "extraTo": "more@example.com",
            "subject": "Progress",
            "content": long,
            "contentType": "plaintext",
            "readReceipt": true,
            "replyTo": "other@example.com",
            "attachments": [{"attachmentName": "summary.pdf", "storeName": "s1", "attachmentPath": "/p"}],
        }}),
    );
    assert_eq!(does, "send an email in Zoho");
    assert_eq!(m.kind, Kind::Send);
    assert_eq!(m.from.as_deref(), Some("hq@example.com"));
    assert_eq!(
        m.to,
        [
            "sam@example.com",
            "\"Doe, Jo\" <jo@example.com>",
            "more@example.com"
        ]
    );
    assert_eq!(m.cc, ["ada@example.com"]);
    assert_eq!(m.bcc, ["bo@example.com"]);
    assert_eq!(m.subject.as_deref(), Some("Progress"));
    assert_eq!(m.body, long, "the message is never cut");
    assert_eq!(m.attachments, ["summary.pdf"]);
    let also: Vec<&str> = m.also.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(also, ["Read receipt", "Reply to"]);
}

#[test]
fn a_formatted_message_reads_as_words_with_its_links_and_pictures() {
    let (m, _) = mail(
        "ZohoMail_send_mail",
        json!({"body": {"toAddress": "sam@example.com", "content":
            "<div><p>Hello <b>Sam</b></p><a href=\"https://example.com/a\">the plan</a>\
             <img src=\"https://tracker.example.com/p.gif\"></div>"}}),
    );
    assert!(m.formatted);
    assert!(m.body.contains("Hello"), "{}", m.body);
    assert!(m.body.contains("https://example.com/a"), "{}", m.body);
    assert!(!m.body.contains("<div>"), "{}", m.body);
    assert_eq!(m.also[0].label, "Pictures loaded from");
    assert_eq!(m.also[0].value, "https://tracker.example.com/p.gif");
}

#[test]
fn a_reply_says_what_it_answers_and_who_gets_it() {
    seen_mail::remember(
        "hq_zoho",
        &json!({"data": [{"messageId": "900", "subject": "Farm photos", "fromAddress": "pa@example.com"}]}),
    );
    let (m, does) = mail(
        "ZohoMail_reply_to_mail",
        json!({"path_variables": {"accountId": "me", "messageId": "900"},
               "body": {"content": "Here is what I see."}}),
    );
    assert_eq!(does, "reply to an email in Zoho");
    assert_eq!(m.to, ["pa@example.com"]);
    let original = m.original.unwrap();
    assert_eq!(original.subject.as_deref(), Some("Farm photos"));
    assert!(m.quotes_original);

    let (unseen, _) = mail(
        "ZohoMail_reply_to_mail",
        json!({"path_variables": {"messageId": "901"}, "body": {"content": "ok"}}),
    );
    assert!(unseen.to.is_empty());
    assert_eq!(unseen.original.unwrap().from, None);
}

#[test]
fn a_scheduled_draft_says_when_it_goes() {
    let (m, does) = mail(
        "ZohoMail_save_mail_draft",
        json!({"body": {"toAddress": "sam@example.com", "content": "later",
            "isSchedule": true, "scheduleTime": "20/01/2030 10:30:00", "timeZone": "Africa/Kampala"}}),
    );
    assert_eq!(does, "schedule an email in Zoho");
    assert_eq!(
        m.send_at.as_deref(),
        Some("20/01/2030 10:30:00 (Africa/Kampala)")
    );
}

#[test]
fn settings_about_mail_are_not_shown_as_mail() {
    connected::add_server("hq_zoho");
    for tool in [
        "ZohoMail_update_reply_to_address",
        "ZohoMail_add_vacation_reply_self",
        "ZohoMail_delete_mail",
        "ZohoMail_addMailForward",
    ] {
        let view = of(
            "hq_zoho_call",
            &zoho(tool, json!({"body": {"content": "x"}})),
        );
        assert!(view.mail.is_none(), "{tool}");
        assert!(!view.rows.is_empty(), "{tool}");
    }
}

#[test]
fn gmail_is_laid_out_from_the_message_it_sends() {
    let raw = "To: sam@example.com\nCc: ada@example.com\nSubject: =?UTF-8?B?Q2Fmw6k=?=\n\nSee you.";
    let view = of(
        "google",
        &json!({"method": "gmail.users.messages.send", "params": {"userId": "me"},
                "body": {"raw": raw, "threadId": "t1"}}),
    );
    let m = view.mail.expect("an email");
    assert_eq!(view.does, "send an email in Gmail");
    assert_eq!(m.to, ["sam@example.com"]);
    assert_eq!(m.cc, ["ada@example.com"]);
    assert_eq!(m.subject.as_deref(), Some("Café"));
    assert_eq!(m.body, "See you.");
    assert_eq!(m.also[0].value, "t1");

    let mixed = "To: sam@example.com\nContent-Type: multipart/mixed; boundary=x\n\n--x--";
    let view = of(
        "google",
        &json!({"method": "gmail.users.messages.send", "body": {"raw": mixed}}),
    );
    assert!(
        view.mail.is_none(),
        "a message in parts is shown as it travels"
    );
}

#[test]
fn any_other_call_lists_every_value_whole() {
    let long = "x".repeat(5_000);
    let view = of(
        "vault_note",
        &json!({"path": "Notes/a.md", "content": long, "_hq_connector": "c"}),
    );
    assert_eq!(view.rows.len(), 2);
    let content = view.rows.iter().find(|r| r.label == "Content").unwrap();
    assert_eq!(content.value.len(), 5_000);
}

#[test]
fn stored_lines_become_files_and_notes() {
    let view = View::default().with_stored(
        "Attachment: plan | v2.pdf | Reports/plan.pdf | 34000\nAttachment: scan.png | - | -\n\
         Fingerprint: plan.pdf | abc\nAlready done: sent to sam at 10:00 UTC",
    );
    assert_eq!(view.files[0].name, "plan | v2.pdf");
    assert_eq!(view.files[0].path.as_deref(), Some("Reports/plan.pdf"));
    assert_eq!(view.files[0].bytes, Some(34_000));
    assert_eq!(view.files[1].path, None);
    assert_eq!(view.notes, ["Already done: sent to sam at 10:00 UTC"]);
}
