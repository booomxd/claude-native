//! Turns a tool call into words and lines a person can read.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Plain,
    Added,
    Removed,
    /// About the lines, not one of them.
    Note,
}

pub type Line = (Mark, String);

/// One line for the conversation, such as "Read main.rs".
pub fn summary(name: &str, input: &Value) -> String {
    let text = |key: &str| input[key].as_str().unwrap_or_default();
    let file = |key: &str| {
        text(key)
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let (verb, what) = match name {
        "Bash" | "PowerShell" => ("Run", text("command").to_owned()),
        "Read" => ("Read", file("file_path")),
        "Write" => ("Write", file("file_path")),
        "Edit" => ("Edit", file("file_path")),
        "NotebookEdit" => ("Edit", file("notebook_path")),
        "Grep" | "Glob" => ("Search", text("pattern").to_owned()),
        "WebFetch" => ("Fetch", text("url").to_owned()),
        "WebSearch" => ("Search the web", text("query").to_owned()),
        "Agent" | "Task" => ("Agent", text("description").to_owned()),
        "Skill" => ("Skill", text("skill").to_owned()),
        "AskUserQuestion" => ("Question for you", String::new()),
        _ => match name.strip_prefix("mcp__").and_then(|n| n.split_once("__")) {
            Some((server, tool)) => return format!("{server}: {tool}"),
            None => (name, String::new()),
        },
    };
    let mut lines = what.lines();
    let first = lines.next().unwrap_or_default();
    let more = if lines.next().is_some() { " …" } else { "" };
    format!("{verb} {first}{more}").trim_end().to_owned()
}

/// Everything in the call. Permission prompts rely on this leaving nothing out.
pub fn detail(name: &str, input: &Value) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut add = |mark, text: &str| lines.extend(text.lines().map(|l| (mark, l.to_owned())));
    let Some(fields) = input.as_object() else {
        add(Mark::Plain, &input.to_string());
        return lines;
    };
    // The fields shown bare, in order; every other field follows by name.
    let known: &[(&str, Mark)] = match name {
        "Bash" | "PowerShell" => &[("command", Mark::Plain)],
        "Write" => &[("file_path", Mark::Plain), ("content", Mark::Added)],
        "Edit" => &[
            ("file_path", Mark::Plain),
            ("old_string", Mark::Removed),
            ("new_string", Mark::Added),
        ],
        "Read" => &[("file_path", Mark::Plain)],
        _ => &[],
    };
    let mut shown = Vec::new();
    for &(key, mark) in known {
        if let Some(text) = fields.get(key).and_then(Value::as_str) {
            add(mark, text);
            shown.push(key);
        }
    }
    for (key, value) in fields {
        if !shown.contains(&key.as_str()) {
            let text = match value {
                Value::String(s) => s.clone(),
                other => serde_json::to_string_pretty(other).unwrap_or_default(),
            };
            add(Mark::Plain, &format!("{key}: {text}"));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summaries_are_short() {
        assert_eq!(
            summary("Read", &json!({"file_path": r"C:\a\main.rs"})),
            "Read main.rs"
        );
        assert_eq!(summary("Bash", &json!({"command": "ls\nrm x"})), "Run ls …");
        assert_eq!(summary("mcp__github__list", &json!({})), "github: list");
        assert_eq!(summary("Mystery", &json!({"a": 1})), "Mystery");
    }

    #[test]
    fn details_leave_nothing_out() {
        let input = json!({"command": "ls", "dangerouslyDisableSandbox": true, "timeout": 5});
        let text: Vec<_> = detail("Bash", &input).into_iter().map(|l| l.1).collect();
        assert_eq!(
            text,
            ["ls", "dangerouslyDisableSandbox: true", "timeout: 5"]
        );

        let edit = json!({"file_path": "a.rs", "old_string": "x", "new_string": "y\nz", "replace_all": true});
        let marks: Vec<_> = detail("Edit", &edit).into_iter().map(|l| l.0).collect();
        use Mark::*;
        assert_eq!(marks, [Plain, Removed, Added, Added, Plain]);
    }
}
