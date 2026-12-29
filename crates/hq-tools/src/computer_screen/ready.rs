//! Asked before the owner is: whether a computer could do what a yes would allow. A card for a
//! screen HQ could look at and not click, or one that is locked, spends the owner's yes on
//! nothing, so the call is turned down with everything that is in the way named at once.

use hq_screen::{permission_fix, permission_names};

use super::*;

/// Fails when the computer says it cannot be used, from one fresh `screen.status`. A phone, and
/// HQ's own, are left to the call itself.
pub(super) fn before_asking(target: &Target, args: &Value) -> Result<()> {
    if !phone_of(args).is_empty() || matches!(target, Target::ThisPhone) {
        return Ok(());
    }
    let status = target.screen(&seat(args), "screen.status", &json!({}))?;
    match unusable(&status, drives(args)) {
        Some(why) => bail!(
            "{} cannot be used for that right now: {why} The owner was not asked. Tell them what to do there, then make the call again.",
            host_of(args)
        ),
        None => Ok(()),
    }
}

/// Why a status rules a yes out, from what it states outright. Both permissions count whatever
/// the call is, since the yes is for seeing and clicking. An older host says `false` for a display
/// that is only asleep and gives no reason, so a bare `false` is let through.
pub(super) fn unusable(status: &Value, acting: bool) -> Option<String> {
    if status["supported"] == false {
        return Some("HQ there cannot show its screen.".into());
    }
    let missing: Vec<&str> = status["missing"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut why = Vec::new();
    if let Some(names) = permission_names(&missing) {
        // An older host sends no `fix` of its own.
        let fix = status["fix"]
            .as_str()
            .map(str::to_string)
            .or_else(|| permission_fix(&missing, None))
            .unwrap_or_default();
        why.push(format!("hq there is not allowed {names}. {fix}"));
    }
    if status["locked"] == true {
        why.push(
            "It is locked, and only the owner can unlock it (Unlock on the Screen page).".into(),
        );
    }
    if acting && missing.contains(&"input") {
        why.push("It takes no clicks or typing from a program.".into());
    }
    if why.is_empty() {
        let can = if acting { "can_act" } else { "can_look" };
        return status["note"]
            .as_str()
            .filter(|_| status[can] == false)
            .map(str::to_string);
    }
    Some(why.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_that_says_it_cannot_is_not_worth_asking_about() {
        let why = |v: Value| unusable(&v, false);
        assert!(why(json!({"supported": false})).is_some());
        let none = json!({"supported": true, "can_look": false, "note": "no display"});
        assert_eq!(why(none).as_deref(), Some("no display"));
        // Asleep but usable, and an older host that gives no reason: both are asked about.
        assert!(why(json!({"supported": true, "can_look": true, "note": "asleep"})).is_none());
        assert!(why(json!({"supported": true, "can_look": false, "missing": []})).is_none());
        let locked = why(json!({"supported": true, "locked": true})).unwrap();
        assert!(locked.contains("locked"), "{locked}");
    }

    #[test]
    fn everything_in_the_way_is_said_at_once_even_for_a_look() {
        // Looking alone needs no Accessibility, but the yes is for clicking too.
        let status = json!({"supported": true, "can_look": true, "can_act": false,
            "missing": ["accessibility"]});
        assert!(unusable(&status, false).unwrap().contains("Accessibility"));
        let both = json!({"supported": true, "missing": ["screen_recording", "accessibility"],
            "locked": true});
        let why = unusable(&both, false).unwrap();
        assert!(why.contains("Screen Recording and Accessibility"), "{why}");
        assert!(why.contains("remove it with"), "{why}");
        assert!(why.contains("locked"), "{why}");
    }

    #[test]
    fn hqs_own_chat_is_turned_down_before_a_card() {
        let target = Target::Scripted(Box::new(|method, _| {
            assert_eq!(method, "screen.status");
            Ok(json!({"supported": true, "can_act": false, "missing": ["accessibility"]}))
        }));
        let act = json!({"action": "act", "host": "desk", "actions": [{"type": "move"}]});
        let why = before_asking(&target, &act).unwrap_err().to_string();
        assert!(why.contains("The owner was not asked"), "{why}");
        assert!(why.contains("Accessibility"), "{why}");
    }
}
