// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

//! Static check of `Settings { schema: "..." }` blocks in QML files against
//! compiled schemas: the schema must exist, and no properties may be declared,
//! since they are all created from the schema.
//!
//! This is a tokenizer plus a shallow parser, not a QML engine: it validates
//! what is written inside `Settings` blocks. Uses of the properties elsewhere
//! are not seen.
//!
//! This module is also compiled into `build.rs`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::schema::CompiledSchemas;

const MODULE_URI: &str = "Liri.Settei";
const ELEMENT: &str = "Settings";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LintError {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl fmt::Display for LintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.file.display(),
            self.line,
            self.column,
            self.message
        )
    }
}

/// Lists `*.qml` files below `dir`, sorted.
pub fn find_qml_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(&current)? {
            let entry = entry?;
            let path = entry.path();
            // `file_type` does not follow symlinks, so there are no cycles.
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "qml") {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Validates every QML file below `dir`.
pub fn validate_qml_dir(
    dir: impl AsRef<Path>,
    compiled: &CompiledSchemas,
) -> Result<(), Vec<LintError>> {
    let dir = dir.as_ref();
    let file_error = |file: &Path, message: String| LintError {
        file: file.to_owned(),
        line: 0,
        column: 0,
        message,
    };
    let files = find_qml_files(dir).map_err(|e| vec![file_error(dir, e.to_string())])?;
    let mut errors = Vec::new();
    for file in files {
        match fs::read_to_string(&file) {
            Ok(source) => errors.extend(validate_qml_source(&file, &source, compiled)),
            Err(e) => errors.push(file_error(&file, e.to_string())),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Validates one QML document; `file` is only used in messages.
pub fn validate_qml_source(
    file: &Path,
    source: &str,
    compiled: &CompiledSchemas,
) -> Vec<LintError> {
    let tokens = match Lexer::new(source).tokenize() {
        Ok(tokens) => tokens,
        Err((line, column, message)) => {
            return vec![LintError {
                file: file.to_owned(),
                line,
                column,
                message,
            }];
        }
    };
    let mut linter = Linter {
        file,
        tokens: &tokens,
        compiled,
        errors: Vec::new(),
    };
    linter.run();
    linter.errors
}

// ---------------------------------------------------------------------------
// Tokenizer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ident,
    Number,
    Str,
    /// Template or regular expression literal; contents are irrelevant.
    Other,
    Punct,
}

#[derive(Debug)]
struct Token {
    kind: Kind,
    /// Source text, or the decoded contents of a string.
    text: String,
    line: usize,
    column: usize,
    newline_before: bool,
}

impl Token {
    fn is(&self, punct: char) -> bool {
        self.kind == Kind::Punct && self.text.starts_with(punct)
    }

    fn is_ident(&self, name: &str) -> bool {
        self.kind == Kind::Ident && self.text == name
    }
}

type LexError = (usize, usize, String);

struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
    column: usize,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            chars: source.trim_start_matches('\u{feff}').chars().peekable(),
            line: 1,
            column: 1,
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.chars.peek().copied()
    }

    fn peek_second(&self) -> Option<char> {
        self.chars.clone().nth(1)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.chars.next()?;
        if c == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(c)
    }

    fn tokenize(mut self) -> Result<Vec<Token>, LexError> {
        let mut tokens: Vec<Token> = Vec::new();
        let mut newline = false;
        while let Some(c) = self.peek() {
            let (line, column) = (self.line, self.column);
            if c.is_whitespace() {
                newline |= c == '\n';
                self.bump();
                continue;
            }
            if c == '/' && self.peek_second() == Some('/') {
                while self.peek().is_some_and(|c| c != '\n') {
                    self.bump();
                }
                continue;
            }
            if c == '/' && self.peek_second() == Some('*') {
                newline |= self.block_comment()?;
                continue;
            }

            let (kind, text) = if c == '"' || c == '\'' {
                (Kind::Str, self.string()?)
            } else if c == '`' {
                self.template()?;
                (Kind::Other, String::new())
            } else if c == '/' && regex_allowed(tokens.last()) && self.regex() {
                (Kind::Other, String::new())
            } else if c.is_ascii_digit()
                || (c == '.' && self.peek_second().is_some_and(|d| d.is_ascii_digit()))
            {
                (Kind::Number, self.number())
            } else if c.is_alphabetic() || c == '_' || c == '$' {
                let mut word = String::new();
                while let Some(c) = self
                    .peek()
                    .filter(|&c| c.is_alphanumeric() || c == '_' || c == '$')
                {
                    word.push(c);
                    self.bump();
                }
                (Kind::Ident, word)
            } else {
                self.bump();
                (Kind::Punct, c.to_string())
            };
            tokens.push(Token {
                kind,
                text,
                line,
                column,
                newline_before: std::mem::take(&mut newline),
            });
        }
        Ok(tokens)
    }

    /// Returns whether the comment spanned lines.
    fn block_comment(&mut self) -> Result<bool, LexError> {
        let start = (self.line, self.column);
        self.bump();
        self.bump();
        let mut previous = ' ';
        let mut newline = false;
        while let Some(c) = self.bump() {
            if previous == '*' && c == '/' {
                return Ok(newline);
            }
            newline |= c == '\n';
            previous = c;
        }
        Err((start.0, start.1, "unterminated comment".into()))
    }

    fn string(&mut self) -> Result<String, LexError> {
        let start = (self.line, self.column);
        let unterminated = || (start.0, start.1, "unterminated string".to_owned());
        let quote = self.bump().ok_or_else(unterminated)?;
        let mut out = String::new();
        while let Some(c) = self.bump() {
            match c {
                c if c == quote => return Ok(out),
                '\n' => break,
                '\\' => {
                    let escape = self.bump().ok_or_else(unterminated)?;
                    match escape {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        'v' => out.push('\u{b}'),
                        '0' => out.push('\0'),
                        'x' => out.push(self.code_point(2)?),
                        'u' => out.push(self.code_point(4)?),
                        '\n' => {}
                        other => out.push(other),
                    }
                }
                c => out.push(c),
            }
        }
        Err(unterminated())
    }

    /// The digits of `\x..`, `\u....` or `\u{...}`.
    fn code_point(&mut self, digits: usize) -> Result<char, LexError> {
        let braced = digits == 4 && self.peek() == Some('{');
        let mut hex = String::new();
        if braced {
            self.bump();
            while let Some(c) = self.bump().filter(|&c| c != '}') {
                hex.push(c);
            }
        } else {
            hex.extend((0..digits).filter_map(|_| self.bump()));
        }
        // Lone surrogates are legal in JavaScript but not in a Rust string.
        u32::from_str_radix(&hex, 16)
            .ok()
            .map(|n| char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER))
            .ok_or_else(|| (self.line, self.column, "invalid escape".into()))
    }

    fn template(&mut self) -> Result<(), LexError> {
        let start = (self.line, self.column);
        self.bump();
        while let Some(c) = self.bump() {
            match c {
                '`' => return Ok(()),
                '\\' => {
                    self.bump();
                }
                '$' if self.peek() == Some('{') => {
                    self.bump();
                    self.interpolation()?;
                }
                _ => {}
            }
        }
        Err((start.0, start.1, "unterminated template literal".into()))
    }

    /// Skips the code of `${ ... }`, including the closing brace.
    fn interpolation(&mut self) -> Result<(), LexError> {
        let mut depth = 1;
        while let Some(c) = self.peek() {
            match c {
                '"' | '\'' => {
                    self.string()?;
                }
                '`' => self.template()?,
                '/' if self.peek_second() == Some('*') => {
                    self.block_comment()?;
                }
                _ => {
                    self.bump();
                    if c == '{' {
                        depth += 1;
                    } else if c == '}' {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(());
                        }
                    }
                }
            }
        }
        Err((self.line, self.column, "unterminated '${'".into()))
    }

    /// Consumes a regular expression literal if one ends on this line.
    fn regex(&mut self) -> bool {
        let mut ahead = self.chars.clone();
        ahead.next();
        let mut length = 1;
        let mut in_class = false;
        loop {
            let Some(c) = ahead.next() else { return false };
            length += 1;
            match c {
                '\n' => return false,
                '\\' => {
                    if ahead.next().is_none_or(|c| c == '\n') {
                        return false;
                    }
                    length += 1;
                }
                '[' => in_class = true,
                ']' => in_class = false,
                '/' if !in_class => break,
                _ => {}
            }
        }
        for _ in 0..length {
            self.bump();
        }
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.bump();
        }
        true
    }

    fn number(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            let exponent_sign = matches!(c, '+' | '-')
                && out.ends_with(['e', 'E'])
                && !out.starts_with("0x")
                && !out.starts_with("0X");
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || exponent_sign {
                out.push(c);
                self.bump();
            } else {
                break;
            }
        }
        out
    }
}

/// Whether a `/` after `previous` can start a regular expression.
fn regex_allowed(previous: Option<&Token>) -> bool {
    match previous {
        None => true,
        Some(t) if t.kind == Kind::Punct => !matches!(t.text.as_str(), ")" | "]" | "}"),
        Some(t) if t.kind == Kind::Ident => matches!(
            t.text.as_str(),
            "return"
                | "typeof"
                | "case"
                | "delete"
                | "void"
                | "throw"
                | "new"
                | "in"
                | "of"
                | "instanceof"
                | "else"
                | "do"
                | "yield"
                | "await"
        ),
        Some(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Shallow parser and checks
// ---------------------------------------------------------------------------

struct Linter<'a> {
    file: &'a Path,
    tokens: &'a [Token],
    compiled: &'a CompiledSchemas,
    errors: Vec<LintError>,
}

impl<'a> Linter<'a> {
    fn token(&self, index: usize) -> Option<&'a Token> {
        self.tokens.get(index)
    }

    fn punct_at(&self, index: usize, punct: char) -> bool {
        self.token(index).is_some_and(|t| t.is(punct))
    }

    fn error(&mut self, at: &Token, message: impl Into<String>) {
        self.errors.push(LintError {
            file: self.file.to_owned(),
            line: at.line,
            column: at.column,
            message: message.into(),
        });
    }

    /// Names given to our module by `import Liri.Settei 1.0 as X`.
    fn import_aliases(&self) -> Vec<&'a str> {
        let mut aliases = Vec::new();
        for (i, token) in self.tokens.iter().enumerate() {
            if !token.is_ident("import") {
                continue;
            }
            let line: Vec<&Token> = self.tokens[i + 1..]
                .iter()
                .take_while(|t| !t.newline_before && !t.is(';'))
                .collect();
            let uri: String = line
                .iter()
                .take_while(|t| t.kind != Kind::Number && !t.is_ident("as"))
                .map(|t| t.text.as_str())
                .collect();
            if uri == MODULE_URI {
                if let Some(position) = line.iter().position(|t| t.is_ident("as")) {
                    if let Some(alias) = line.get(position + 1) {
                        aliases.push(alias.text.as_str());
                    }
                }
            }
        }
        aliases
    }

    /// Whether the `Settings` identifier at `i` opens an object of our type.
    fn opens_block(&self, i: usize, aliases: &[&str]) -> bool {
        if !self.punct_at(i + 1, '{') {
            return false;
        }
        let mut start = i;
        if i >= 2 && self.punct_at(i - 1, '.') {
            if !aliases.contains(&self.tokens[i - 2].text.as_str()) {
                return false;
            }
            start = i - 2;
        }
        // `function f(): Settings {` is a return type, not an object.
        !(start >= 2 && self.punct_at(start - 1, ':') && self.punct_at(start - 2, ')'))
    }

    fn run(&mut self) {
        let aliases = self.import_aliases();
        for i in 0..self.tokens.len() {
            if self.tokens[i].is_ident(ELEMENT) && self.opens_block(i, &aliases) {
                self.check_block(i);
            }
        }
    }

    /// Whether the token at `i` begins a member of the block opened at `open`.
    fn starts_member(&self, i: usize, open: usize) -> bool {
        let previous = &self.tokens[i - 1];
        !previous.is('.')
            && (i == open + 1
                || self.tokens[i].newline_before
                || previous.is(';')
                || previous.is('}'))
    }

    fn check_block(&mut self, element: usize) {
        let open = element + 1;
        let mut depth = 0usize;
        let mut schema: Option<(&'a Token, bool)> = None;
        let mut declarations = Vec::new();
        let mut closed = false;

        let mut i = open + 1;
        while let Some(token) = self.token(i) {
            if token.is('{') || token.is('(') || token.is('[') {
                depth += 1;
            } else if token.is('}') || token.is(')') || token.is(']') {
                if depth == 0 {
                    closed = token.is('}');
                    break;
                }
                depth -= 1;
            } else if depth == 0 {
                if token.is_ident("schema")
                    && self.punct_at(i + 1, ':')
                    && self.starts_member(i, open)
                {
                    if let Some(value) = self.token(i + 2) {
                        let literal = value.kind == Kind::Str && self.ends_expression(i + 3);
                        schema = Some((value, literal));
                    }
                } else if token.is_ident("property")
                    && !self.punct_at(i + 1, ':')
                    && !self.punct_at(i + 1, '.')
                    && !self.tokens[i - 1].is('.')
                {
                    declarations.push(token);
                }
            }
            i += 1;
        }

        let at = &self.tokens[element];
        if !closed {
            self.error(at, "unbalanced braces in Settings block");
            return;
        }
        let Some((value, literal)) = schema else {
            self.error(at, "Settings has no 'schema'");
            return;
        };
        if !literal {
            self.error(
                value,
                "'schema' must be a string literal so it can be checked",
            );
            return;
        }
        if !self.compiled.schemas.contains_key(&value.text) {
            self.error(value, format!("unknown schema '{}'", value.text));
        }
        for declaration in declarations {
            self.error(
                declaration,
                "Settings cannot declare properties: they are created from the schema",
            );
        }
    }

    /// Whether an expression ending just before `index` is complete there.
    fn ends_expression(&self, index: usize) -> bool {
        match self.token(index) {
            None => true,
            Some(t) if t.is(';') || t.is('}') => true,
            // A new line ends it unless it starts with an operator.
            Some(t) => {
                t.newline_before
                    && !(t.kind == Kind::Punct && !t.is('}'))
                    && !t.is_ident("in")
                    && !t.is_ident("instanceof")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compiled() -> CompiledSchemas {
        let xml = r#"<schemalist>
          <schema id="org.test" path="/org/test/">
            <key name="enabled" type="bool"><default>true</default></key>
          </schema>
        </schemalist>"#;
        CompiledSchemas::from_xml_sources(&[(PathBuf::from("t.settei.xml"), xml.into())], true)
            .unwrap()
    }

    fn lint_source(source: &str) -> Vec<String> {
        validate_qml_source(Path::new("Test.qml"), source, &compiled())
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn accepts_a_valid_block() {
        let errors = lint_source(
            r#"import Liri.Settei 1.0
            Settings {
                id: settings
                schema: "org.test"
                locale: "it_IT"
                onValueChanged: (key, value) => { var property = { schema: 1 }; }
                onSettingsChanged: f("}")
                function f(x) { return /[}"']/.test(x) ? `${x}}` : "}" }
            }
            "#,
        );
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn reports_schema_problems() {
        let missing = lint_source("Settings { id: s }");
        assert!(missing[0].contains("no 'schema'"), "{missing:?}");

        let unknown = lint_source("Item {\n  Settings { schema: \"org.nope\" }\n}");
        assert_eq!(unknown, ["Test.qml:2:22: unknown schema 'org.nope'"]);

        let dynamic = lint_source("Settings { schema: root.id }");
        assert!(dynamic[0].contains("string literal"), "{dynamic:?}");

        // Only the nested block's schema counts for the nested block.
        let nested = lint_source("Item { property var s: Settings { schema: \"org.nope\" } }");
        assert_eq!(nested.len(), 1, "{nested:?}");
    }

    #[test]
    fn reports_property_declarations() {
        for declaration in [
            "property bool enabled",
            "readonly property int helper: 1",
            "default property alias other: item.data",
        ] {
            let errors = lint_source(&format!(
                "Settings {{\n  schema: \"org.test\"\n  {declaration}\n}}"
            ));
            assert_eq!(errors.len(), 1, "{declaration} -> {errors:?}");
            assert!(errors[0].contains("cannot declare"), "{errors:?}");
        }
    }

    #[test]
    fn reports_positions_and_handles_aliases_and_comments() {
        let source = "import Liri.Settei 1.0 as S\n\
                      // Settings { schema: \"commented\" }\n\
                      /* Settings { } */\n\
                      Item {\n\
                      \x20 S.Settings {\n\
                      \x20   schema: \"org.test\"\n\
                      \x20   property bool nope\n\
                      \x20 }\n\
                      \x20 Other.Settings { }\n\
                      \x20 property string text: \"Settings {\"\n\
                      \x20 function make(): Settings { return null }\n\
                      }\n";
        let errors = lint_source(source);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("Test.qml:7:5:"), "{errors:?}");
    }

    #[test]
    fn walks_directories() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/Bad.qml"), "Settings { schema: \"x\" }").unwrap();
        fs::write(dir.path().join("notes.txt"), "Settings {").unwrap();
        let errors = validate_qml_dir(dir.path(), &compiled()).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].file.ends_with("sub/Bad.qml"));
        assert!(validate_qml_dir(dir.path().join("missing"), &compiled()).is_err());
    }
}
