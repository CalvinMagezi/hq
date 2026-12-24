"""Prints SQL that fills an empty HQ database with an invented week, for screenshots.

Usage: python3 -I seed.py <main thread id> <YYYY-MM-DD, the day shown on screen> [calm] > seed.sql
With "calm" nothing waits for an answer.
Every name, project and event here is made up. Notes are written by seed-vault.sh beside this file.
"""
import datetime as dt
import json
import sys

MAIN, DAY = sys.argv[1], dt.date.fromisoformat(sys.argv[2])
TZ = dt.timezone(dt.timedelta(hours=3))
CALM = "calm" in sys.argv[3:]
out = []


def at(days, hhmm):
    h, m = map(int, hhmm.split(":"))
    return dt.datetime.combine(DAY + dt.timedelta(days=days), dt.time(h, m), TZ).astimezone(dt.timezone.utc)


def iso(when):
    return when.strftime("%Y-%m-%dT%H:%M:%S.000000+00:00")


def plain(when):
    return when.strftime("%Y-%m-%d %H:%M:%S")


def q(v):
    if v is None:
        return "NULL"
    if isinstance(v, (int, float)):
        return str(v)
    return "'" + str(v).replace("'", "''") + "'"


def row(table, **cols):
    out.append(f"INSERT OR REPLACE INTO {table} ({', '.join(cols)}) VALUES ({', '.join(q(v) for v in cols.values())});")


out += ["BEGIN;", "DELETE FROM value_items;", f"DELETE FROM chat_messages WHERE thread_id={q(MAIN)};"]

TOPICS = [
    ("cafe", "Café website", "Booking form is fixed and in review. The menu photos are the last thing missing.", 0, "09:36"),
    ("garden", "Garden planner", "Beds two and three are planned. Seeds arrive Friday.", 0, "08:10"),
    ("trip", "Trip to the lakes", "Three cabins compared. You liked the one with the boat.", -1, "19:45"),
    ("reading", "Reading group", "Next meeting is the 14th. Two chapters left to read.", -2, "20:05"),
]
for tid, name, line, day, clock in TOPICS:
    when = at(day, clock)
    row("topics", id=f"tp-{tid}", thread_id=MAIN, tag=name.lower().replace(" ", "-").replace("é", "e"), name=name,
        name_source="owner", state="open", created_at=iso(at(-9, "10:00")), last_activity_at=iso(when))

n = 0


def say(role, text, when, topic=None, thread=MAIN, **meta):
    global n
    n += 1
    mid = f"demo-{n:03d}"
    row("chat_messages", message_id=mid, thread_id=thread, role=role, content=text, created_at=iso(when),
        meta=json.dumps(meta) if meta else None)
    if topic:
        row("topic_messages", message_id=mid, thread_id=thread, topic_id=f"tp-{topic}", source="turn", assigned_at=iso(when))
    return mid


EARLIER = [
    ("reading", -2, "19:58", "When does the reading group meet next?", "On the **14th**. You have two chapters left, about 40 minutes of reading."),
    ("trip", -1, "19:40", "Compare the three cabins for me.", "I put them in a note, **Cabins by the lake**. The one with the boat costs least per bed and is closest to the water."),
    ("garden", 0, "08:06", "What goes in beds two and three?", "Beans in two and courgettes in three, so the beans do not shade the basil. It is in your **Garden planner** note."),
]
latest = {}
for topic, day, clock, ask, answer in EARLIER:
    say("user", ask, at(day, clock), topic)
    latest[topic] = say("assistant", answer, at(day, clock), topic)

say("assistant", "Good morning. Three things today:\n\n1. **The café booking form** is fixed and waits for your look.\n"
    "2. **Seeds** need ordering by Friday to be here for the first warm week.\n3. **Lunch with the reading group** is at 13:00.\n\n"
    "I would start with the booking form. It takes five minutes.", at(0, "07:30"),
    quick_replies=["Show me the form", "Order the seeds first"])
say("user", "What is left before the café site goes live?", at(0, "09:31"), "cafe")
last = say("assistant", "Two things, from your **Café launch list** note:\n\n- **Menu photos.** Six dishes, none added yet.\n"
           "- **Booking form.** Fixed last night and in review. All 14 checks pass.\n\nEverything else is ticked. "
           "Want me to ask for the photos?", at(0, "09:31"), "cafe", quick_replies=["Yes, draft the message", "Not today"])
say("user", "Yes. And remind me about the seeds on Friday at 9.", at(0, "09:36"), "cafe")
last = say("assistant", "Done.\n\n- The message is in your Vault as a **draft**. Nothing was sent.\n"
           "- I will remind you to **order the seeds on Friday at 09:00**.", at(0, "09:36"), "cafe")
for tid, name, line, day, clock in TOPICS:
    row("topic_summaries", topic_id=f"tp-{tid}", summary=line, line=line, upto_message_id=latest.get(tid, last), covers=6, model="",
        updated_at=iso(at(day, clock)))

row("chat_threads", thread_id="topic-cafe", title="Café website", thread_type="topic", initiated_by="user", status="active",
    created_at=iso(at(-9, "10:00")), updated_at=iso(at(0, "09:36")), platform="web", topic_id="tp-cafe")
say("user", "Can the booking form say when we are full?", at(-1, "20:40"), "cafe", "topic-cafe")
say("assistant", "Yes. It now counts seats per half hour and shows **Full** instead of letting people book.\n\n"
    "Claude Code made the change on your laptop and the tests pass. It waits for your review.", at(-1, "21:02"), "cafe", "topic-cafe")
say("user", "Great. Use the green from the logo for the button.", at(0, "08:55"), "cafe", "topic-cafe")
say("assistant", "Changed, and checked against the background so the label stays easy to read.", at(0, "09:02"), "cafe", "topic-cafe")

row("initiatives", id="in-cafe", space_id="professional", name="Café website", slug="cafe-website", id_prefix="CAFE", next_sequence=9)
row("initiatives", id="in-home", space_id="personal", name="Home and garden", slug="home-garden", id_prefix="HOME", next_sequence=9)
TASKS = [
    ("in-cafe", "CAFE-1", "Booking form says when we are full", "ready_for_review", "high", 0),
    ("in-cafe", "CAFE-2", "Add photos to the menu page", "to_do", "high", 1),
    ("in-cafe", "CAFE-3", "Opening hours in the footer", "in_progress", "normal", 1),
    ("in-cafe", "CAFE-4", "Page loads in under two seconds", "complete", "normal", -2),
    ("in-cafe", "CAFE-5", "Contact page with a map", "complete", "low", -3),
    ("in-home", "HOME-1", "Order the seeds", "to_do", "normal", 3),
    ("in-home", "HOME-2", "Bike service: brake pads and chain", "to_do", "low", 4),
    ("in-home", "HOME-3", "Plan beds two and three", "complete", "normal", -1),
    ("in-home", "HOME-4", "Compare cabins for the lakes", "in_progress", "normal", 2),
]
for ini, did, title, status, prio, due in TASKS:
    row("tasks", id=f"tk-{did.lower()}", initiative_id=ini, display_id=did, title=title, status=status, priority=prio,
        due_date=str(DAY + dt.timedelta(days=due)), created_by="owner", created_at=plain(at(-6, "10:00")),
        updated_at=plain(at(min(due, 0), "08:00")), completed_at=plain(at(due, "18:00")) if status == "complete" else None)


def item(iid, source, kind, title, body, when, link=None):
    row("value_items", id=iid, source_task=source, kind=kind, title=title, body=body, score=0.9, state="pending",
        created_at=iso(when), expires_at=iso(when + dt.timedelta(days=7)), link=link)


if not CALM:
    item("ap-1", "owner-approval", "action_needed", "Push the booking form to GitHub", "git push origin booking-form", at(0, "09:33"))
    row("owner_approvals", item_id="ap-1", tool="host_run",
    args=json.dumps({"host": "laptop", "cwd": "/Users/you/projects/cafe-site", "argv": ["git", "push", "origin", "booking-form"]}),
    created_at=plain(at(0, "09:33")), why="The booking form is ready for review.")

row("reminders", id="rm-seeds", title="Order the seeds", status="active", due_at=int(at(3, "09:00").timestamp()),
    occurrence_at=int(at(3, "09:00").timestamp()), tz="Africa/Nairobi", source="chat",
    created_at=int(at(0, "09:36").timestamp()), updated_at=int(at(0, "09:36").timestamp()))
for eid, title, start, end in [("ev1", "Reading group lunch", "13:00", "14:00"), ("ev2", "Café tasting", "16:30", "17:30")]:
    row("calendar_events", account="demo", event_id=eid, title=title, starts_at=int(at(0, start).timestamp()),
        ends_at=int(at(0, end).timestamp()), seen_at=int(at(0, "07:00").timestamp()))

row("machines", id="laptop", name="Laptop", kind="laptop", roles='["helper_host"]', created_at=int(at(-20, "10:00").timestamp()),
    last_seen=int(at(0, "09:40").timestamp()), checked_at=int(at(0, "09:40").timestamp()))
MEMORIES = ["Prefers short answers with the next step first.", "The café opens at 7:30 and closes on Mondays.", "Allergic to walnuts."]
for i, text in enumerate(MEMORIES, 1):
    row("memories", id=i, content=text, source="chat", importance=0.7, created_at=int(at(-i, "12:00").timestamp()), raw_text=text,
        summary=text, status="active", origin="owner", provenance="owner_stated")
out.append("COMMIT;")
print("\n".join(out))
