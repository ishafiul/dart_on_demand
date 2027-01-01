//! `.env` files for `dod env set --file`, and for pasting into the console,
//! which reads them the same way (`web/apps/console/src/lib/env-file.ts`, with
//! the same cases in `tests/env-files.json`).
//!
//! Not `dotenvy`: it fills in `$NAME` from this machine, and a value here must
//! reach the app as it's written, like a password with a `$`, or `${PORT}`,
//! which the node fills in.

/// The variables of a `.env` file, in its order. A name given twice has its
/// last value.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
    let mut vars: Vec<(String, String)> = Vec::new();
    let mut rest = text.as_str();
    let mut line = 1;
    while !rest.is_empty() {
        let (first, after) = rest.split_once('\n').unwrap_or((rest, ""));
        let entry = first.trim();
        if entry.is_empty() || entry.starts_with('#') {
            (rest, line) = (after, line + 1);
            continue;
        }
        let entry = entry.strip_prefix("export ").unwrap_or(entry);
        let name = entry.split_once('=').map(|(name, _)| name.trim());
        // Never the line itself: it may be part of a secret.
        let name = name.filter(|n| is_name(n)).ok_or_else(|| format!("line {line}: expected NAME=value"))?;
        let value = &rest[first.find('=').expect("found above") + 1..];
        let value = value.trim_start_matches([' ', '\t']);
        let (value, after) = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let (value, after) = quoted(&value[1..], quote).ok_or_else(|| format!("line {line}: {name} has no closing {quote}"))?;
                let (end, next) = after.split_once('\n').unwrap_or((after, ""));
                if !matches!(end.trim().chars().next(), None | Some('#')) {
                    return Err(format!("line {line}: {name} goes on after its closing {quote}"));
                }
                (value, next)
            }
            _ => {
                let (value, next) = value.split_once('\n').unwrap_or((value, ""));
                (plain(value).to_string(), next)
            }
        };
        line += rest[..rest.len() - after.len()].matches('\n').count();
        rest = after;
        match vars.iter_mut().find(|(n, _)| n == name) {
            Some(v) => v.1 = value,
            None => vars.push((name.to_string(), value)),
        }
    }
    Ok(vars)
}

fn is_name(s: &str) -> bool {
    !s.starts_with(|c: char| c.is_ascii_digit()) && !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Without quotes, a value ends at its line, or at a ` #`.
fn plain(value: &str) -> &str {
    let comment = value.char_indices().find(|(i, c)| *c == '#' && (*i == 0 || value[..*i].ends_with([' ', '\t'])));
    value[..comment.map_or(value.len(), |(i, _)| i)].trim()
}

/// What's in the quotes, over as many lines as it takes, and what follows
/// them. Only double quotes have escapes.
fn quoted(text: &str, quote: char) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            c if c == quote => return Some((value, &text[i + 1..])),
            '\\' if quote == '"' => match chars.next()?.1 {
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                c @ ('"' | '\\' | '$') => value.push(c),
                other => value.extend(['\\', other]),
            },
            c => value.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::parse;
    use serde_json::Value;

    #[test]
    fn reads_files_as_the_console_does() {
        let cases: Vec<Value> = serde_json::from_str(include_str!("../tests/env-files.json")).unwrap();
        assert!(cases.len() > 10);
        for c in cases {
            let read = parse(c["file"].as_str().unwrap());
            match c.get("error") {
                Some(e) => assert_eq!(read.unwrap_err(), e.as_str().unwrap(), "{c}"),
                None => assert_eq!(serde_json::to_value(read.unwrap()).unwrap(), c["vars"], "{c}"),
            }
        }
    }
}
