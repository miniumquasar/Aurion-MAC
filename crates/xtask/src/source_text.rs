//! Reading source text for the scans: which characters are code, which are
//! comment and which are the text of a string.
//!
//! A scan for a call or an operator must not be fooled by a comment or by
//! the words of a label, and must not be blind to code that a line break
//! or a space sets apart. These are small lexers, not parsers: they know
//! comments, quotes and, for scripts, the `${...}` parts of a template.

/// What one character of a source file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Code.
    Code,
    /// Inside a comment, the comment marks included.
    Comment,
    /// Inside a string, a character literal or the fixed part of a
    /// template, the quotes included.
    Text,
}

/// Whether `character` can stand inside an identifier.
pub fn is_identifier(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// The positions in `characters` where `word` stands as a whole word.
pub fn whole_words(characters: &[char], word: &str) -> Vec<usize> {
    let word: Vec<char> = word.chars().collect();
    let mut positions = Vec::new();
    if word.is_empty() || characters.len() < word.len() {
        return positions;
    }
    for start in 0..=characters.len() - word.len() {
        let end = start + word.len();
        if characters[start..end] == word[..]
            && (start == 0 || !is_identifier(characters[start - 1]))
            && (end == characters.len() || !is_identifier(characters[end]))
        {
            positions.push(start);
        }
    }
    positions
}

/// The line, counted from one, of the character at `index`.
pub fn line_of(characters: &[char], index: usize) -> usize {
    1 + characters[..index.min(characters.len())]
        .iter()
        .filter(|character| **character == '\n')
        .count()
}

/// The first character at or after `index` that is not white space.
pub fn next_visible(characters: &[char], index: usize) -> Option<char> {
    characters
        .get(index..)?
        .iter()
        .copied()
        .find(|character| !character.is_whitespace())
}

/// The last character before `index` that is not white space.
pub fn previous_visible(characters: &[char], index: usize) -> Option<char> {
    characters[..index.min(characters.len())]
        .iter()
        .rev()
        .copied()
        .find(|character| !character.is_whitespace())
}

/// The code of a classified text: every character that is not code becomes
/// a space, and line breaks stay, so positions and lines are unchanged.
pub fn code_only(classified: &[(char, Kind)]) -> Vec<char> {
    classified
        .iter()
        .map(|(character, kind)| match kind {
            Kind::Code => *character,
            Kind::Comment | Kind::Text if *character == '\n' => '\n',
            Kind::Comment | Kind::Text => ' ',
        })
        .collect()
}

/// Where the lexer of a script is.
enum ScriptMode {
    Code,
    LineComment,
    BlockComment,
    Quoted(char),
    Template,
}

/// Classifies TypeScript or JavaScript text, JSX included.
///
/// A quote that does not close on its own line is taken as an apostrophe
/// in the text of a page, not as the start of a string.
pub fn classify_script(text: &str) -> Vec<(char, Kind)> {
    let characters: Vec<char> = text.chars().collect();
    let mut classified = Vec::with_capacity(characters.len());
    let mut modes = vec![ScriptMode::Code];
    // For each `${` that is open: the braces opened inside it.
    let mut braces: Vec<usize> = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        let next = characters.get(index + 1).copied();
        let regex = regex_end(&characters, index, &classified);
        let mut push = |kind: Kind, count: usize, index: &mut usize| {
            for offset in 0..count {
                if let Some(character) = characters.get(*index + offset) {
                    classified.push((*character, kind));
                }
            }
            *index += count;
        };
        match modes.last().unwrap_or(&ScriptMode::Code) {
            ScriptMode::Code => match character {
                '/' if next == Some('/') && comment_may_start(&characters, index) => {
                    modes.push(ScriptMode::LineComment);
                    push(Kind::Comment, 2, &mut index);
                }
                '/' if next == Some('*') => {
                    modes.push(ScriptMode::BlockComment);
                    push(Kind::Comment, 2, &mut index);
                }
                '/' if regex.is_some() => {
                    let end = regex.unwrap_or(index + 1);
                    push(Kind::Text, end - index, &mut index);
                }
                '"' | '\'' => {
                    let closes = opens_string(&characters, index)
                        && closing_quote(&characters, index).is_some();
                    if closes {
                        modes.push(ScriptMode::Quoted(character));
                        push(Kind::Text, 1, &mut index);
                    } else {
                        push(Kind::Code, 1, &mut index);
                    }
                }
                '`' => {
                    modes.push(ScriptMode::Template);
                    push(Kind::Text, 1, &mut index);
                }
                '{' if !braces.is_empty() => {
                    if let Some(open) = braces.last_mut() {
                        *open += 1;
                    }
                    push(Kind::Code, 1, &mut index);
                }
                '}' if !braces.is_empty() => {
                    if braces.last() == Some(&0) {
                        // The end of a `${...}`: back in the template.
                        braces.pop();
                        modes.pop();
                        push(Kind::Text, 1, &mut index);
                    } else {
                        if let Some(open) = braces.last_mut() {
                            *open -= 1;
                        }
                        push(Kind::Code, 1, &mut index);
                    }
                }
                _ => push(Kind::Code, 1, &mut index),
            },
            ScriptMode::LineComment => {
                if character == '\n' {
                    modes.pop();
                    push(Kind::Code, 1, &mut index);
                } else {
                    push(Kind::Comment, 1, &mut index);
                }
            }
            ScriptMode::BlockComment => {
                if character == '*' && next == Some('/') {
                    modes.pop();
                    push(Kind::Comment, 2, &mut index);
                } else {
                    push(Kind::Comment, 1, &mut index);
                }
            }
            ScriptMode::Quoted(quote) => {
                let quote = *quote;
                if character == '\\' {
                    push(Kind::Text, 2, &mut index);
                } else {
                    if character == quote {
                        modes.pop();
                    }
                    push(Kind::Text, 1, &mut index);
                }
            }
            ScriptMode::Template => {
                if character == '\\' {
                    push(Kind::Text, 2, &mut index);
                } else if character == '`' {
                    modes.pop();
                    push(Kind::Text, 1, &mut index);
                } else if character == '$' && next == Some('{') {
                    modes.push(ScriptMode::Code);
                    braces.push(0);
                    push(Kind::Text, 2, &mut index);
                } else {
                    push(Kind::Text, 1, &mut index);
                }
            }
        }
    }
    classified
}

/// The position of the quote that closes the one at `open`, when it stands
/// on the same line.
fn closing_quote(characters: &[char], open: usize) -> Option<usize> {
    let quote = characters[open];
    let mut index = open + 1;
    while index < characters.len() {
        match characters[index] {
            '\n' => return None,
            '\\' => index += 2,
            character if character == quote => return Some(index),
            _ => index += 1,
        }
    }
    None
}

/// Whether the `//` at `index` starts a comment. Straight after a colon it
/// is the middle of a URL in the text of a page (`http://`), and straight
/// after a word it is text as well. Reading such a mark as code hides
/// nothing; reading it as a comment would hide the rest of the line.
fn comment_may_start(characters: &[char], index: usize) -> bool {
    index
        .checked_sub(1)
        .is_none_or(|before| !is_identifier(characters[before]) && characters[before] != ':')
}

/// Whether the quote at `index` can open a string. Straight after a letter
/// or a digit it is an apostrophe or an inch mark in the text of a page
/// (`Don't`, `5" disk`).
fn opens_string(characters: &[char], index: usize) -> bool {
    index
        .checked_sub(1)
        .is_none_or(|before| !is_identifier(characters[before]))
}

/// Words after which a `/` begins a regular expression.
const BEFORE_REGEX: [&str; 13] = [
    "return", "typeof", "case", "in", "of", "delete", "void", "throw", "new", "else", "do",
    "await", "yield",
];

/// The end of the regular expression literal that starts at `slash`, or
/// `None` when the slash is a division, a comment mark or the end of a
/// tag. A regular expression stands only where a value is expected: at the
/// start, after an operator or an opening bracket, or after one of a few
/// words. It ends on its own line.
fn regex_end(characters: &[char], slash: usize, before: &[(char, Kind)]) -> Option<usize> {
    if characters.get(slash) != Some(&'/')
        || matches!(characters.get(slash + 1), None | Some('/' | '*' | '>'))
    {
        return None;
    }
    let last = before
        .iter()
        .rposition(|(character, kind)| *kind != Kind::Comment && !character.is_whitespace());
    let value_expected = match last.map(|position| (position, before[position])) {
        None => true,
        Some((_, (_, Kind::Text | Kind::Comment))) => false,
        // After the arrow of a function: `(x) => /^a$/.test(x)`.
        Some((position, ('>', Kind::Code))) => {
            position > 0 && before[position - 1] == ('=', Kind::Code)
        }
        Some((_, (character, Kind::Code))) if "(,=:[!&|?{;+-*%~^".contains(character) => true,
        Some((position, (character, Kind::Code))) if is_identifier(character) => {
            let start = before[..=position]
                .iter()
                .rposition(|(character, kind)| *kind != Kind::Code || !is_identifier(*character))
                .map_or(0, |boundary| boundary + 1);
            let word: String = before[start..=position]
                .iter()
                .map(|(character, _)| *character)
                .collect();
            BEFORE_REGEX.contains(&word.as_str())
        }
        Some(_) => false,
    };
    if !value_expected {
        return None;
    }
    let mut index = slash + 1;
    let mut in_class = false;
    while index < characters.len() {
        match characters[index] {
            '\n' => return None,
            '\\' => index += 2,
            '[' => {
                in_class = true;
                index += 1;
            }
            ']' => {
                in_class = false;
                index += 1;
            }
            '/' if !in_class => {
                // The flags after the closing slash belong to the literal.
                let mut end = index + 1;
                while end < characters.len() && is_identifier(characters[end]) {
                    end += 1;
                }
                return Some(end);
            }
            _ => index += 1,
        }
    }
    None
}

/// Classifies Rust source text: line and nested block comments, strings,
/// raw strings and character literals. A lifetime is code.
pub fn classify_rust(text: &str) -> Vec<(char, Kind)> {
    let characters: Vec<char> = text.chars().collect();
    let mut classified: Vec<(char, Kind)> = Vec::with_capacity(characters.len());
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        let next = characters.get(index + 1).copied();
        // The end, exclusive, of what starts here, and what it is.
        let (end, kind) = match character {
            '/' if next == Some('/') => {
                let end = characters[index..]
                    .iter()
                    .position(|character| *character == '\n')
                    .map_or(characters.len(), |offset| index + offset);
                (end, Kind::Comment)
            }
            '/' if next == Some('*') => (block_comment_end(&characters, index), Kind::Comment),
            '"' => {
                let hashes = raw_string_hashes(&characters, index);
                (string_end(&characters, index, hashes), Kind::Text)
            }
            '\'' => match character_literal_end(&characters, index) {
                Some(end) => (end, Kind::Text),
                None => (index + 1, Kind::Code),
            },
            _ => (index + 1, Kind::Code),
        };
        for character in &characters[index..end] {
            classified.push((*character, kind));
        }
        index = end;
    }
    classified
}

/// The end of the block comment that starts at `start`; comments nest.
fn block_comment_end(characters: &[char], start: usize) -> usize {
    let mut depth = 0_usize;
    let mut index = start;
    while index < characters.len() {
        let pair = (characters[index], characters.get(index + 1).copied());
        if pair == ('/', Some('*')) {
            depth += 1;
            index += 2;
        } else if pair == ('*', Some('/')) {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return index;
            }
        } else {
            index += 1;
        }
    }
    characters.len()
}

/// For the quote at `quote`: `Some(n)` when it opens a raw string with `n`
/// hashes (`r"`, `r#"`, `br##"`), else `None`.
fn raw_string_hashes(characters: &[char], quote: usize) -> Option<usize> {
    let mut start = quote;
    while start > 0 && characters[start - 1] == '#' {
        start -= 1;
    }
    let hashes = quote - start;
    if start == 0 || characters[start - 1] != 'r' {
        return None;
    }
    // The `r`, with an optional `b` or `c` before it, must begin a token.
    let mut prefix = start - 1;
    if prefix > 0 && matches!(characters[prefix - 1], 'b' | 'c') {
        prefix -= 1;
    }
    let begins_token = prefix == 0 || !is_identifier(characters[prefix - 1]);
    begins_token.then_some(hashes)
}

/// The end of the string whose opening quote is at `quote`.
fn string_end(characters: &[char], quote: usize, raw_hashes: Option<usize>) -> usize {
    let mut index = quote + 1;
    while index < characters.len() {
        match (characters[index], raw_hashes) {
            ('\\', None) => index += 2,
            ('"', None) => return index + 1,
            ('"', Some(hashes)) => {
                let closing = characters[index + 1..]
                    .iter()
                    .take(hashes)
                    .filter(|character| **character == '#')
                    .count();
                if closing == hashes {
                    return index + 1 + hashes;
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    characters.len()
}

/// The end of the character literal that starts at `tick`, or `None` when
/// the tick starts a lifetime.
fn character_literal_end(characters: &[char], tick: usize) -> Option<usize> {
    match (characters.get(tick + 1), characters.get(tick + 2)) {
        (Some('\\'), _) => {
            // An escape: up to the closing tick on this line.
            let mut index = tick + 3;
            while index < characters.len() && characters[index] != '\n' {
                if characters[index] == '\'' {
                    return Some(index + 1);
                }
                index += 1;
            }
            None
        }
        (Some(_), Some('\'')) => Some(tick + 3),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words left when everything that is not code is blanked. The
    /// blanked text keeps its length and its line breaks.
    fn code_words(text: &str, classified: &[(char, Kind)]) -> Vec<String> {
        let code: String = code_only(classified).into_iter().collect();
        assert_eq!(
            code.chars().count(),
            text.chars().count(),
            "length of {text:?}"
        );
        assert_eq!(
            code.matches('\n').count(),
            text.matches('\n').count(),
            "line breaks of {text:?}"
        );
        code.split_whitespace().map(str::to_owned).collect()
    }

    fn script(text: &str) -> Vec<String> {
        code_words(text, &classify_script(text))
    }

    fn rust(text: &str) -> Vec<String> {
        code_words(text, &classify_rust(text))
    }

    #[test]
    fn a_whole_word_has_no_identifier_character_beside_it() {
        let characters: Vec<char> = "isNumber(Number(x)) + Number".chars().collect();
        assert_eq!(whole_words(&characters, "Number"), vec![9, 22]);
        assert_eq!(whole_words(&characters, "Numbers"), Vec::<usize>::new());
        assert_eq!(whole_words(&[], "x"), Vec::<usize>::new());
    }

    #[test]
    fn lines_and_neighbours_are_found() {
        let characters: Vec<char> = "a\n  b\n\nc".chars().collect();
        assert_eq!(line_of(&characters, 0), 1);
        assert_eq!(line_of(&characters, 4), 2);
        assert_eq!(line_of(&characters, 7), 4);
        assert_eq!(next_visible(&characters, 1), Some('b'));
        assert_eq!(previous_visible(&characters, 4), Some('a'));
        assert_eq!(next_visible(&characters, 8), None);
        assert_eq!(previous_visible(&characters, 0), None);
    }

    #[test]
    fn script_comments_and_strings_are_not_code() {
        assert_eq!(script("a // b\nc"), ["a", "c"]);
        assert_eq!(script("a /* b\n c */ d"), ["a", "d"]);
        assert_eq!(
            script(r#"x = "a // b" + 'c' + y"#),
            ["x", "=", "+", "+", "y"]
        );
        assert_eq!(script(r#"s = "a \" b"; t"#), ["s", "=", ";", "t"]);
        // A URL in a string is not a comment.
        assert_eq!(script(r#"u = "http://x"; v"#), ["u", "=", ";", "v"]);
    }

    #[test]
    fn the_expressions_of_a_template_are_code() {
        assert_eq!(script("`a ${b + c} d` + e"), ["b", "+", "c", "+", "e"]);
        assert_eq!(script("`${ {k: v}.k } z`"), ["{k:", "v}.k"]);
        assert_eq!(script("`a ${`b ${c}`} d`"), ["c"]);
    }

    #[test]
    fn an_apostrophe_in_page_text_does_not_hide_the_rest_of_the_line() {
        assert_eq!(script("<p>Don't</p>{f(x)}"), ["<p>Don't</p>{f(x)}"]);
        assert_eq!(script("a = 'x'\nb = 'y"), ["a", "=", "b", "=", "'y"]);
    }

    #[test]
    fn rust_comments_strings_and_characters_are_not_code() {
        assert_eq!(rust("a // b\nc"), ["a", "c"]);
        assert_eq!(rust("a /* b /* c */ d */ e"), ["a", "e"]);
        assert_eq!(rust(r#"x = "1.5 // y"; z"#), ["x", "=", ";", "z"]);
        assert_eq!(rust(r#"x = "a\"b"; z"#), ["x", "=", ";", "z"]);
        assert_eq!(
            rust(r"c = '.'; d = '\''; e"),
            ["c", "=", ";", "d", "=", ";", "e"]
        );
        assert_eq!(
            rust(r#"b = b'x'; s = b"y"; z"#),
            ["b", "=", "b", ";", "s", "=", "b", ";", "z"]
        );
    }

    #[test]
    fn rust_raw_strings_end_at_their_own_closing_mark() {
        assert_eq!(rust(r##"r = r"a\"; z"##), ["r", "=", "r", ";", "z"]);
        // The marks before the opening quote stay; the scans do not read them.
        assert_eq!(rust(r##"r = r#"a " b"#; z"##), ["r", "=", "r#", ";", "z"]);
        assert_eq!(
            rust(r###"r = br##"a "# b"##; z"###),
            ["r", "=", "br##", ";", "z"]
        );
    }

    #[test]
    fn a_regular_expression_is_not_code() {
        assert_eq!(
            script("const re = /[/*]/; f(x); /* c */ g"),
            ["const", "re", "=", ";", "f(x);", "g"]
        );
        assert_eq!(
            script(r"const re = /a\//; f(x)"),
            ["const", "re", "=", ";", "f(x)"]
        );
        assert_eq!(
            script(r#"const q = /'/; f(x); const s = 'y'"#),
            ["const", "q", "=", ";", "f(x);", "const", "s", "="]
        );
        assert_eq!(
            script(r"ok = /^-?\d+$/.test(a.b)"),
            ["ok", "=", ".test(a.b)"]
        );
        assert_eq!(script("return /x/g.test(y)"), ["return", ".test(y)"]);
        assert_eq!(
            script("f = (x) => /^a$/.test(x)"),
            ["f", "=", "(x)", "=>", ".test(x)"]
        );
    }

    #[test]
    fn a_division_and_a_tag_are_code() {
        assert_eq!(script("a / b / c"), ["a", "/", "b", "/", "c"]);
        assert_eq!(
            script("x = total / 2; y = n / m"),
            ["x", "=", "total", "/", "2;", "y", "=", "n", "/", "m"]
        );
        assert_eq!(
            script("<X a={b} /><Y c={d} />"),
            ["<X", "a={b}", "/><Y", "c={d}", "/>"]
        );
        assert_eq!(
            script("<td>{a}</td><td>{b}</td>"),
            ["<td>{a}</td><td>{b}</td>"]
        );
    }

    #[test]
    fn quotes_and_slashes_in_page_text_hide_nothing() {
        assert_eq!(
            script("<p>Don't {f(x)} isn't</p>"),
            ["<p>Don't", "{f(x)}", "isn't</p>"]
        );
        assert_eq!(
            script(r#"<p>5" disk {f(x)} 3" disk</p>"#),
            ["<p>5\"", "disk", "{f(x)}", "3\"", "disk</p>"]
        );
        assert_eq!(
            script("<p>See http://example.com {f(x)}</p>"),
            ["<p>See", "http://example.com", "{f(x)}</p>"]
        );
    }

    #[test]
    fn a_rust_lifetime_is_code() {
        assert_eq!(
            rust("fn f<'a>(x: &'a str) -> &'static str"),
            ["fn", "f<'a>(x:", "&'a", "str)", "->", "&'static", "str"]
        );
        assert_eq!(
            rust(r#"let x: &'static str = "0.5";"#),
            ["let", "x:", "&'static", "str", "=", ";"]
        );
    }
}
