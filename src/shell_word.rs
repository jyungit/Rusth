/// Parse just a simple shell word, never substitutions, pipelines or globs.
/// Keep the user's spelling intact and escape only the suffix we insert.
pub(crate) struct PathWord {
    pub value: String,
    pub multiple: bool,
    pub quote: Option<char>,
    pub tilde: bool,
}

pub(crate) fn word(args: &str) -> Option<PathWord> {
    let mut value = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut tilde = false;
    let mut multiple = false;
    for c in args.chars() {
        if c.is_control() {
            return None;
        }
        if escaped {
            if quote == Some('"') && !matches!(c, '"' | '\\' | '$' | '\u{60}') {
                value.push('\\');
            }
            value.push(c);
            escaped = false;
        } else if Some(c) == quote {
            quote = None;
        } else if quote == Some('\'') {
            value.push(c);
        } else if c == '\\' {
            escaped = true;
        } else if matches!(c, '$' | '\u{60}' | '!') {
            return None;
        } else if quote.is_some() {
            value.push(c);
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c == ' ' {
            value.clear();
            multiple = true;
            tilde = false;
        } else if matches!(
            c,
            '|' | '&' | ';' | '(' | ')' | '<' | '>' | '*' | '?' | '[' | ']' | '{' | '}' | '#'
        ) {
            return None;
        } else {
            tilde |= c == '~' && value.is_empty();
            value.push(c);
        }
    }
    (!escaped && !value.starts_with('-')).then_some(PathWord {
        value,
        multiple,
        quote,
        tilde,
    })
}
