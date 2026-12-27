use crate::{
    lexer::{Kind, Token},
    parser::Layout,
};

pub(crate) fn format(source: &str, tokens: &[Token], layout: &Layout) -> String {
    let mut output = String::new();
    let mut depth = 0usize;
    let mut previous: Option<&Token> = None;
    let mut pending_break = false;
    for token in tokens {
        if matches!(token.kind, Kind::Newline | Kind::End) {
            continue;
        }
        let start = token.span.start.offset;
        if previous.is_some_and(|previous| token.span.start.line > previous.span.end.line + 1)
            && (layout.before.contains(&start) || token.kind == Kind::Comment)
        {
            newline(&mut output);
            output.push('\n');
        }
        if token.kind == Kind::Comment {
            let inline =
                previous.is_some_and(|previous| previous.span.end.line == token.span.start.line);
            if !inline {
                newline(&mut output);
            }
            append(&mut output, &token.text, depth, inline);
            if token.text.starts_with("//") || token.text.contains('\n') {
                newline(&mut output);
            } else if pending_break {
                newline(&mut output);
            }
            previous = Some(token);
            continue;
        }
        if token.text == ";" {
            pending_break = true;
            continue;
        }
        if layout.closes.contains(&start) {
            depth = depth.saturating_sub(1);
            newline(&mut output);
        } else if layout.before.contains(&start)
            || (pending_break && !matches!(token.text.as_str(), "else" | ","))
        {
            newline(&mut output);
        }
        let space = previous.is_some_and(|previous| needs_space(previous, token, layout));
        append(
            &mut output,
            &source[start..token.span.end.offset],
            depth,
            space,
        );
        pending_break = layout.after.contains(&token.span.end.offset);
        if layout.opens.contains(&start) {
            depth += 1;
            newline(&mut output);
        }
        previous = Some(token);
    }
    newline(&mut output);
    output
}

fn newline(output: &mut String) {
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
}

fn append(output: &mut String, text: &str, depth: usize, space: bool) {
    if output.is_empty() || output.ends_with('\n') {
        output.push_str(&"  ".repeat(depth));
    } else if space && !output.ends_with(' ') {
        output.push(' ');
    }
    output.push_str(text);
}

fn needs_space(previous: &Token, token: &Token, layout: &Layout) -> bool {
    let left = previous.text.as_str();
    let right = token.text.as_str();
    if previous.kind == Kind::Comment {
        return true;
    }
    if layout.space_after.contains(&previous.span.end.offset) {
        return true;
    }
    if matches!(right, ")" | "]" | "," | ":" | ".") || matches!(left, "(" | "[" | "." | "#" | "@") {
        return false;
    }
    if layout.tight_after.contains(&previous.span.end.offset) {
        // Do not merge separate operators into a different token.
        return matches!(
            (left, right),
            ("-", ">") | ("!", "=") | ("+", "=") | ("-", "=")
        );
    }
    if right == "(" {
        return !matches!(previous.kind, Kind::Word | Kind::Slot) && !matches!(left, ")" | "]")
            || matches!(
                left,
                "return"
                    | "if"
                    | "while"
                    | "repeat"
                    | "match"
                    | "in"
                    | "and"
                    | "or"
                    | "not"
                    | "implies"
                    | "try"
                    | "spawn"
                    | "await"
                    | "ref"
                    | "mut"
                    | "take"
                    | "let"
                    | "var"
                    | "for"
            );
    }
    if right == "[" {
        return !matches!(previous.kind, Kind::Word) && !matches!(left, ")" | "]")
            || matches!(
                left,
                "return" | "in" | "try" | "await" | "spawn" | "ref" | "mut" | "take"
            );
    }
    if left == "{" && right == "}" {
        return false;
    }
    if right == "{" && matches!(left, "set" | ".") {
        return false;
    }
    true
}
