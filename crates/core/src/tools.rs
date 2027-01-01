//! Names, descriptions and categories of Claude Code's tools.

/// "github" for mcp__github__create_issue. Connectors with an id for a name become "connector 1a59c906".
pub fn mcp_server(tool: &str) -> Option<String> {
    let srv = tool.strip_prefix("mcp__")?.split("__").next()?;
    Some(if is_uuid(srv) { format!("connector {}", &srv[..8]) } else { srv.to_string() })
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}

pub fn label(tool: &str) -> String {
    match mcp_server(tool) {
        None => tool.to_string(),
        Some(srv) => format!("{srv} · {}", tool.rsplit("__").next().unwrap_or(tool)),
    }
}

/// The icon for a tool.
pub fn icon(tool: Option<&str>) -> &'static str {
    let n = tool.unwrap_or("").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["bash", "powershell", "terminal"]) {
        "Terminal"
    } else if n == "read" || has(&["read_page", "get_page_text"]) {
        "File"
    } else if matches!(n.as_str(), "edit" | "write" | "multiedit" | "notebookedit") {
        "Edit"
    } else if has(&["grep", "glob", "search", "find"]) {
        "Search"
    } else if has(&["web", "browser", "chrome", "navigate"]) {
        "Globe"
    } else if matches!(n.as_str(), "agent" | "task") || has(&["session"]) {
        "Robot"
    } else if n == "skill" {
        "Bolt"
    } else if has(&["plan", "todo", "wrap_up"]) {
        "List"
    } else if n.starts_with("mcp__") || n.contains(" · ") {
        "Puzzle"
    } else {
        "Tool"
    }
}
