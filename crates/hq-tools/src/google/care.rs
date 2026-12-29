//! Which Google calls ask the owner. The list is of what does not: a method nobody has thought about
//! here, and any detail of a known one that is not on its list, asks.

use serde_json::Value;

use super::Call;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Care {
    /// Changes nothing.
    Look,
    /// Saves something only the owner sees. Runs, once HQ has seen that the place is not shared.
    Private,
    Ask,
}

/// The last word of methods that only read. Google spells all of them as GET, which is checked
/// again before one runs.
pub const LOOKS: &[&str] = &[
    "get",
    "list",
    "export",
    "search",
    "batchGet",
    "instances",
    "getProfile",
    "searchContacts",
    "searchDirectoryPeople",
    "listDirectoryPeople",
    "listLabels",
    "getStartPageToken",
];

/// Reads that Google spells as POST.
pub const LOOKS_WITH_POST: &[&str] = &[
    "calendar.freebusy.query",
    "sheets.spreadsheets.developerMetadata.search",
    "sheets.spreadsheets.getByDataFilter",
    "sheets.spreadsheets.values.batchGetByDataFilter",
];

/// Methods that can save something only the owner sees. What else has to hold is in
/// `saves_privately`.
pub const PRIVATE: &[&str] = &[
    "drive.files.create",
    "drive.files.update",
    "docs.documents.create",
    "docs.documents.batchUpdate",
    "slides.presentations.create",
    "slides.presentations.batchUpdate",
    "sheets.spreadsheets.create",
    "sheets.spreadsheets.batchUpdate",
    "sheets.spreadsheets.values.update",
    "sheets.spreadsheets.values.append",
    "sheets.spreadsheets.values.batchUpdate",
    "gmail.users.drafts.create",
    "tasks.tasks.insert",
    "tasks.tasks.patch",
    "tasks.tasks.update",
    "tasks.tasklists.insert",
    "calendar.events.insert",
];

const FILE_FIELDS: &[&str] = &["name", "mimeType", "description", "parents", "starred"];
const EVENT_FIELDS: &[&str] = &[
    "summary",
    "description",
    "location",
    "start",
    "end",
    "recurrence",
    "reminders",
    "colorId",
    "transparency",
    "visibility",
];

/// Edits of a Doc, a deck and a sheet that put in only what is written in the call. Left out: the
/// ones that make Google fetch an address (a picture, a formula such as IMPORTDATA), which could
/// carry text out.
const EDITS: &[&str] = &[
    "insertText",
    "deleteText",
    "deleteContentRange",
    "replaceAllText",
    "updateTextStyle",
    "updateParagraphStyle",
    "createParagraphBullets",
    "deleteParagraphBullets",
    "insertTable",
    "insertTableRow",
    "insertTableColumn",
    "deleteTableRow",
    "deleteTableColumn",
    "insertPageBreak",
    "createNamedRange",
    "createSlide",
    "createShape",
    "createTable",
    "deleteObject",
    "updateSlidesPosition",
    "updatePageElementTransform",
    "addSheet",
    "updateSheetProperties",
    "autoResizeDimensions",
    "updateDimensionProperties",
    "appendDimension",
    "insertDimension",
    "mergeCells",
    "updateBorders",
    "addBanding",
    "sortRange",
];

/// Files Google may turn into its own kind without fetching anything named in them. A web page or a
/// table can hold a picture's address or a formula, so those ask.
const TURNS_SAFELY: &[&str] = &["docx", "pptx", "txt"];

const GOOGLE_KIND: &str = "application/vnd.google-apps.";

/// What a vault file is sent as; `None` for a kind HQ does not hand over.
pub fn mime_of(name: &str) -> Option<&'static str> {
    hq_tool_api::files::file_type(&ext(name)).map(|t| t.mime)
}

fn ext(name: &str) -> String {
    hq_tool_api::files::extension_of(std::path::Path::new(name))
}

/// Whether the body has nothing beyond `fields`.
fn body_only(call: &Call, fields: &[&str]) -> bool {
    call.body
        .as_ref()
        .and_then(Value::as_object)
        .is_none_or(|b| b.keys().all(|k| fields.contains(&k.as_str())))
}

fn params_only(call: &Call, names: &[&str]) -> bool {
    call.params
        .keys()
        .all(|k| k == "fields" || names.contains(&k.as_str()))
}

fn body_text<'a>(call: &'a Call, key: &str) -> &'a str {
    call.body
        .as_ref()
        .and_then(|b| b.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// Every request of a batch is a plain edit.
fn plain_edits(call: &Call) -> bool {
    call.body
        .as_ref()
        .and_then(|b| b.get("requests"))
        .and_then(Value::as_array)
        .is_some_and(|all| {
            !all.is_empty()
                && all.iter().all(|r| {
                    r.as_object()
                        .is_some_and(|o| o.keys().all(|k| EDITS.contains(&k.as_str())))
                })
        })
}

fn saves_privately(call: &Call) -> bool {
    let me = || call.param("userId") == "me";
    match call.method.as_str() {
        "drive.files.create" | "drive.files.update" => {
            let turns = body_text(call, "mimeType").starts_with(GOOGLE_KIND);
            let safe =
                call.file.is_empty() || !turns || TURNS_SAFELY.contains(&ext(&call.file).as_str());
            let (params, fields): (&[&str], &[&str]) = if call.method.ends_with("create") {
                (&["supportsAllDrives"], FILE_FIELDS)
            } else {
                // `parents` would move it.
                (&["fileId"], &["name", "description", "starred"])
            };
            safe && params_only(call, params) && body_only(call, fields)
        }
        "docs.documents.create" | "slides.presentations.create" => {
            params_only(call, &[]) && body_only(call, &["title"])
        }
        "sheets.spreadsheets.create" => params_only(call, &[]) && body_only(call, &["properties"]),
        "docs.documents.batchUpdate" => {
            params_only(call, &["documentId"])
                && body_only(call, &["requests"])
                && plain_edits(call)
        }
        "slides.presentations.batchUpdate" => {
            params_only(call, &["presentationId"])
                && body_only(call, &["requests"])
                && plain_edits(call)
        }
        "sheets.spreadsheets.batchUpdate" => {
            params_only(call, &["spreadsheetId"])
                && body_only(call, &["requests"])
                && plain_edits(call)
        }
        "sheets.spreadsheets.values.update" | "sheets.spreadsheets.values.append" => {
            params_only(
                call,
                &[
                    "spreadsheetId",
                    "range",
                    "valueInputOption",
                    "insertDataOption",
                ],
            ) && call.param("valueInputOption") == "RAW"
        }
        "sheets.spreadsheets.values.batchUpdate" => {
            params_only(call, &["spreadsheetId"])
                && body_only(call, &["valueInputOption", "data"])
                && body_text(call, "valueInputOption") == "RAW"
        }
        "gmail.users.drafts.create" => {
            me() && params_only(call, &["userId"]) && call.file.is_empty()
        }
        "tasks.tasks.insert"
        | "tasks.tasks.patch"
        | "tasks.tasks.update"
        | "tasks.tasklists.insert" => true,
        "calendar.events.insert" => {
            call.param("calendarId") == "primary"
                && params_only(call, &["calendarId"])
                && body_only(call, EVENT_FIELDS)
        }
        _ => false,
    }
}

pub fn of(call: &Call) -> Care {
    let last = call.method.rsplit('.').next().unwrap_or_default();
    if LOOKS.contains(&last) || LOOKS_WITH_POST.contains(&call.method.as_str()) {
        return if call.file.is_empty() && call.body.is_none()
            || LOOKS_WITH_POST.contains(&call.method.as_str())
        {
            Care::Look
        } else {
            Care::Ask
        };
    }
    if !call.shared_place && PRIVATE.contains(&call.method.as_str()) && saves_privately(call) {
        return Care::Private;
    }
    Care::Ask
}

/// Whether a change reaches somebody else: a message, a share, an invitation, a forward. What still
/// waits for the owner while Skip permissions is on.
pub fn reaches_people(call: &Call) -> bool {
    const PLACES: &[&str] = &[
        "permissions",
        "acl",
        "delegates",
        "forwardingAddresses",
        "filters",
        "sendAs",
        "comments",
        "replies",
        "members",
    ];
    if of(call) != Care::Ask {
        return false;
    }
    let mut words = call.method.rsplit('.');
    let last = words.next().unwrap_or_default();
    let place = words.next().unwrap_or_default();
    let has = |k: &str| {
        let filled = |v: &Value| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty());
        call.params.get(k).is_some_and(filled)
            || call
                .body
                .as_ref()
                .and_then(|b| b.get(k))
                .is_some_and(filled)
    };
    // `watch` has Google call an address of the caller's choosing.
    matches!(
        last,
        "send" | "watch" | "updateAutoForwarding" | "updateVacation"
    ) || PLACES.contains(&place) && last != "delete"
        // Into a place others can open, or a move or a save whose place HQ has not looked at.
        || call.shared_place
        || call.params.contains_key("addParents")
        || places(call).iter().any(|_| call.method == "drive.files.create")
        || has("attendees")
        || has("published")
        || matches!(call.param("sendUpdates"), "all" | "externalOnly")
        || call.params.get("sendNotifications").is_some_and(|v| *v == true || v == "true")
}

/// Whether a change takes something away that Google does not bring back.
pub fn deletes_for_good(call: &Call) -> bool {
    let last = call.method.rsplit('.').next().unwrap_or_default();
    matches!(last, "delete" | "batchDelete" | "emptyTrash" | "clear")
}

/// Whether a call takes an event off a calendar, or empties or removes a whole calendar.
pub fn deletes_from_calendar(call: &Call) -> bool {
    match call.method.as_str() {
        "calendar.events.delete" | "calendar.calendars.delete" | "calendar.calendars.clear" => true,
        // Marking an event cancelled deletes it.
        "calendar.events.patch" | "calendar.events.update" => call
            .body
            .as_ref()
            .is_some_and(|b| b["status"] == "cancelled"),
        _ => false,
    }
}

/// Whether a call changes a file that is there already.
pub fn edits_a_file(call: &Call) -> bool {
    matches!(
        call.method.split('.').next(),
        Some("drive" | "docs" | "sheets" | "slides")
    ) && !call.method.ends_with(".create")
}

/// The files and folders an unasked save goes into, by id.
pub fn places(call: &Call) -> Vec<String> {
    let mut out: Vec<String> = ["fileId", "documentId", "spreadsheetId", "presentationId"]
        .iter()
        .filter(|_| edits_a_file(call))
        .filter_map(|k| call.params.get(*k))
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    let parents = call.body.as_ref().and_then(|b| b.get("parents"));
    match parents {
        None => {}
        Some(Value::Array(all)) => out.extend(
            all.iter()
                .map(|p| p.as_str().unwrap_or_default().to_string())
                // The top of the owner's own Drive cannot be shared.
                .filter(|p| p != "root"),
        ),
        Some(_) => out.push(String::new()),
    }
    out
}

/// The first line of a card.
pub fn in_words(method: &str) -> &'static str {
    let last = method.rsplit('.').next().unwrap_or_default();
    match (method, last) {
        (_, "send") => "send this message",
        ("gmail.users.settings.forwardingAddresses.create", _) => "forward your mail",
        ("drive.permissions.create" | "drive.permissions.update", _) => "share a file",
        ("calendar.events.insert" | "calendar.events.patch" | "calendar.events.update", _) => {
            "change your calendar, where others may see it"
        }
        (_, "delete" | "batchDelete" | "emptyTrash" | "trash") => "delete something",
        _ => "change something",
    }
}
