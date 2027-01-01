//! Short, human-readable pieces of text.

use crate::time::{self, Ms};

/// Collapses white space and cuts at `max` characters.
pub fn one_line(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max * 2 + 8));
    let (mut n, mut space) = (0, false);
    for ch in s.chars() {
        if ch.is_whitespace() {
            space = n > 0;
            continue;
        }
        if space {
            out.push(' ');
            n += 1;
            space = false;
        }
        out.push(ch);
        n += 1;
        if n > max {
            break;
        }
    }
    if n > max {
        let cut: String = out.chars().take(max - 1).collect();
        return cut + "…";
    }
    out
}

pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

pub fn tokens(n: i64) -> String {
    let two = |v: f64| {
        let s = format!("{v:.2}");
        s.strip_suffix('0').map(str::to_string).unwrap_or(s)
    };
    match n {
        1_000_000_000.. => two(n as f64 / 1e9) + "B",
        1_000_000.. => two(n as f64 / 1e6) + "M",
        1_000.. => {
            let s = format!("{:.1}", n as f64 / 1e3);
            s.strip_suffix(".0").unwrap_or(&s).to_string() + "k"
        }
        _ => n.to_string(),
    }
}

/// 12345 → 12,345
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        out.insert(0, '-');
    }
    out
}

pub fn ago(t: Ms) -> String {
    if t == 0 {
        return "never".into();
    }
    let d = (time::now() - t).max(0);
    match d {
        d if d < time::MIN => format!("{}s ago", d / time::SEC),
        d if d < time::HOUR => format!("{}m ago", d / time::MIN),
        d if d < time::DAY => format!("{}h ago", d / time::HOUR),
        d => format!("{}d ago", d / time::DAY),
    }
}

/// How long ago, for the narrow column in the sidebar.
pub fn short_age(t: Ms) -> String {
    let d = (time::now() - t).max(0);
    match d {
        d if d < time::MIN => "now".into(),
        d if d < time::HOUR => format!("{} min", d / time::MIN),
        d if d < time::DAY => format!("{} h", d / time::HOUR),
        d => format!("{} d", d / time::DAY),
    }
}

pub fn duration(d: Ms) -> String {
    let d = d.max(0);
    match d {
        d if d < time::MIN => format!("{}s", d / time::SEC),
        d if d < time::HOUR => format!("{}m", d / time::MIN),
        d if d < time::DAY => format!("{}h {}m", d / time::HOUR, d % time::HOUR / time::MIN),
        d => format!("{}d {}h", d / time::DAY, d % time::DAY / time::HOUR),
    }
}

/// claude-opus-5-5 → Opus 5.5
pub fn pretty_model(m: Option<&str>) -> String {
    let Some(m) = m.filter(|m| !m.is_empty()) else { return "Unknown model".into() };
    let id = m.replace("claude-", "").replace("[1m]", "");
    let parts: Vec<&str> = id.split('-').collect();
    if parts.len() >= 3 {
        if let (Ok(a), Ok(b)) = (parts[1].parse::<u32>(), parts[2].parse::<u32>()) {
            return format!("{} {a}.{b}", cap(parts[0]));
        }
    }
    m.to_string()
}

/// Rounds halves away from zero, like the status line always has.
pub fn percent(v: f64) -> String {
    format!("{}%", v.round() as i64)
}

/// Case-insensitive search that keeps byte positions valid. `needle` must already be lower case.
pub fn find_ignore_case(hay: &str, needle_lower: &str) -> Option<usize> {
    if needle_lower.is_empty() {
        return Some(0);
    }
    let first = needle_lower.chars().next()?;
    hay.char_indices().filter(|(_, c)| c.to_lowercase().next() == Some(first)).map(|(i, _)| i).find(|&i| {
        let mut h = hay[i..].chars().flat_map(char::to_lowercase);
        needle_lower.chars().all(|n| h.next() == Some(n))
    })
}
