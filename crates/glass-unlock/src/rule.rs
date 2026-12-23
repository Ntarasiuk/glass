//! Our rule, and its place in `system.login.screensaver`, the list macOS asks before the lock
//! screen opens.
//!
//! Other apps add theirs there too (Codex does), so this edits the list as it finds it and
//! takes out only its own entry. A list in a shape this doesn't know is left alone: a wrong
//! edit here could keep the owner out. Unlocking changes only our own rule, never the list, so
//! whatever another app saves and restores of the list, it can't bring back a yes.

use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub const RIGHT: &str = "system.login.screensaver";
pub const NAME: &str = "dev.glassdesk.unlock";
/// macOS's own password prompt (the lock screen, or a plain dialog).
const PROMPTS: [&str; 2] = ["use-login-window-ui", "authenticate-session-owner-or-admin"];

/// Our rule: a plain yes or no that macOS answers itself.
pub fn ours(open: bool) -> Value {
    json!({
        "class": if open { "allow" } else { "deny" },
        "comment": "Glass: yes only for the moment a pinned passkey unlocks the screen.",
        "version": 1,
    })
}

pub fn is_open(ours: &Value) -> bool {
    ours["class"] == "allow"
}

fn names(right: &Value) -> Vec<&str> {
    match &right["rule"] {
        Value::String(one) => vec![one],
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    }
}

pub fn has_ours(right: &Value) -> bool {
    names(right).contains(&NAME)
}

/// `right` with our rule first, any one of them being enough.
pub fn add(right: &Value) -> Result<Value> {
    let list = names(right);
    ensure!(right["class"] == "rule" && !list.is_empty(), "{RIGHT} isn't a list of rules on this Mac; leaving it alone");
    ensure!(list.iter().any(|r| PROMPTS.contains(r)), "{RIGHT} has no password prompt; leaving it alone");
    let any_one = right["k-of-n"] == 1;
    ensure!(any_one || (right["k-of-n"].is_null() && list.iter().filter(|r| **r != NAME).count() == 1), "{RIGHT} needs several rules to agree; leaving it alone");
    let mut out = right.clone();
    if !has_ours(right) {
        out["rule"] = std::iter::once(NAME).chain(list).collect();
    }
    out["k-of-n"] = json!(1);
    Ok(out)
}

/// `right` without our rule.
pub fn remove(right: &Value) -> Result<Value> {
    if !has_ours(right) {
        return Ok(right.clone());
    }
    let rest: Vec<&str> = names(right).into_iter().filter(|r| *r != NAME).collect();
    ensure!(!rest.is_empty(), "{RIGHT} has no rule but ours; restore it from the backup");
    let mut out = right.clone();
    if rest.len() == 1 {
        // With one rule left it says the same without the count, as macOS ships it.
        out.as_object_mut().unwrap().remove("k-of-n");
    }
    out["rule"] = json!(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock() -> Value {
        json!({"class": "rule", "comment": "…", "rule": ["use-login-window-ui"], "version": 1})
    }

    #[test]
    fn goes_first_and_comes_out_without_a_trace() {
        let with = add(&stock()).unwrap();
        assert_eq!(with["rule"], json!([NAME, "use-login-window-ui"]));
        assert_eq!(with["k-of-n"], 1);
        assert_eq!(add(&with).unwrap(), with);
        assert_eq!(remove(&with).unwrap(), stock());
        assert_eq!(remove(&stock()).unwrap(), stock());
    }

    #[test]
    fn leaves_other_apps_rules_where_they_are() {
        let codex = json!({"class": "rule", "k-of-n": 1, "rule": ["com.openai.sky.CUAService.AuthorizationPlugin.remote", "use-login-window-ui"]});
        let with = add(&codex).unwrap();
        assert_eq!(with["rule"], json!([NAME, "com.openai.sky.CUAService.AuthorizationPlugin.remote", "use-login-window-ui"]));
        assert_eq!(remove(&with).unwrap(), codex);
        // Added after us: stays when we go.
        let later = json!({"class": "rule", "k-of-n": 1, "rule": ["later", NAME, "use-login-window-ui"]});
        assert_eq!(remove(&later).unwrap()["rule"], json!(["later", "use-login-window-ui"]));
        // Gone before us: the count goes with us.
        let alone = json!({"class": "rule", "k-of-n": 1, "rule": [NAME, "use-login-window-ui"]});
        assert_eq!(remove(&alone).unwrap(), json!({"class": "rule", "rule": ["use-login-window-ui"]}));
    }

    #[test]
    fn a_rule_it_doesnt_know_is_left_alone() {
        for odd in [
            json!({"class": "user", "group": "admin"}),
            json!({"class": "rule"}),
            json!({"class": "rule", "rule": []}),
            // All must agree: ours in the list would lock the owner out.
            json!({"class": "rule", "rule": ["smartcard", "use-login-window-ui"]}),
            json!({"class": "rule", "k-of-n": 2, "rule": ["smartcard", "use-login-window-ui"]}),
            // No password prompt to fall back to.
            json!({"class": "rule", "k-of-n": 1, "rule": ["smartcard"]}),
        ] {
            assert!(add(&odd).is_err(), "{odd}");
        }
        assert!(remove(&json!({"class": "rule", "k-of-n": 1, "rule": [NAME]})).is_err());
    }
}
