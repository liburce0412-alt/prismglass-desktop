use std::{fs::File, io::Read, path::Path};

use crate::{Result, settings_file::save_json};

pub const OPEN: usize = 519;
pub const FIRST_KEY: usize = 700;
pub const LAST_KEY: usize = FIRST_KEY + 19;
pub const KEYS: [[(&str, usize); 4]; 5] = [
    [("清空", 700), ("(", 701), (")", 702), ("⌫", 703)],
    [("7", 704), ("8", 705), ("9", 706), ("÷", 707)],
    [("4", 708), ("5", 709), ("6", 710), ("×", 711)],
    [("1", 712), ("2", 713), ("3", 714), ("−", 715)],
    [("0", 716), (".", 717), ("+", 718), ("=", 719)],
];

const FILE: &str = "sidebar-calculator.json";
const MAX_CHARS: usize = 240;
const MAX_DEPTH: u8 = 20;
const MAX_TERMS: u8 = 160;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub expression: String,
    pub result: String,
    pub error: bool,
    pub caret: usize,
    pub selection: Option<(usize, usize)>,
    pub editing: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            expression: String::new(),
            result: "0".into(),
            error: false,
            caret: 0,
            selection: None,
            editing: false,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Key {
    Character(char),
    Clear,
    Backspace,
    Delete,
    Equals,
    Move(Direction, bool),
    SelectAll,
}

#[derive(Clone, Copy)]
pub enum Direction {
    Left,
    Right,
    Home,
    End,
}

impl Key {
    pub fn button(command: usize) -> Option<Self> {
        let offset = command.checked_sub(FIRST_KEY)?;
        match offset {
            0 => Some(Self::Clear),
            3 => Some(Self::Backspace),
            19 => Some(Self::Equals),
            index => Some(Self::Character(
                KEYS.get(index / 4)?.get(index % 4)?.0.chars().next()?,
            )),
        }
    }

    pub fn text(value: char) -> Option<Self> {
        Some(Self::Character(normalize(value)?))
    }
}

fn normalize(value: char) -> Option<char> {
    Some(match value {
        '0'..='9' | '+' | '-' | '.' | '(' | ')' | ' ' | '×' | '÷' => value,
        '*' | '＊' => '×',
        '/' | '／' => '÷',
        '−' | '－' => '-',
        '＋' => '+',
        '．' => '.',
        '（' => '(',
        '）' => ')',
        '０'..='９' => char::from_u32(value as u32 - '０' as u32 + '0' as u32)?,
        other if other.is_whitespace() && !other.is_control() => ' ',
        _ => return None,
    })
}

fn read_expression(input: &str) -> Option<Vec<char>> {
    let chars: Vec<_> = input
        .chars()
        .take(MAX_CHARS + 1)
        .map(normalize)
        .collect::<Option<_>>()?;
    (chars.len() <= MAX_CHARS).then_some(chars)
}

#[derive(Default)]
pub struct Calculator {
    input: Vec<char>,
    caret: usize,
    anchor: usize,
    last: Option<(String, String)>,
    error: Option<ParseError>,
}

impl Calculator {
    pub fn load(root: &Path) -> Self {
        let Some(data) = File::open(root.join(FILE))
            .ok()
            .and_then(|file| serde_json::from_reader::<_, serde_json::Value>(file.take(4096)).ok())
        else {
            return Self::default();
        };
        if data["schema"].as_u64() != Some(1) {
            return Self::default();
        }
        let input = data["expression"]
            .as_str()
            .and_then(read_expression)
            .unwrap_or_default();
        let last = data["lastExpression"].as_str().and_then(|saved| {
            let normalized = read_expression(saved)?;
            let answer = evaluate(&normalized).ok()?;
            Some((normalized.iter().collect(), answer))
        });
        let caret = input.len();
        Self {
            input,
            caret,
            anchor: caret,
            last,
            error: None,
        }
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let expression: String = self.input.iter().collect();
        let completed = self
            .last
            .as_ref()
            .map(|(expression, result)| (expression, result));
        save_json(
            &root.join(FILE),
            &serde_json::json!({
                "schema":1,
                "expression":expression,
                "lastExpression":completed.map(|(value, _)| value),
                "lastResult":completed.map(|(_, value)| value)
            }),
        )
    }

    fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    pub fn view(&self, editing: bool) -> View {
        let (start, end) = self.selection();
        let result = if let Some(error) = self.error {
            error.message().into()
        } else {
            self.last
                .as_ref()
                .map_or_else(|| "0".into(), |(_, answer)| answer.clone())
        };
        View {
            expression: self.input.iter().collect(),
            result,
            error: self.error.is_some(),
            caret: self.caret,
            selection: (start != end).then_some((start, end)),
            editing,
        }
    }

    pub fn end_selection(&mut self) {
        self.anchor = self.caret;
    }

    fn edit(&mut self, start: usize, end: usize, replacement: Option<char>) -> bool {
        if start == end && replacement.is_none() {
            return false;
        }
        self.input.splice(start..end, replacement);
        self.caret = start + usize::from(replacement.is_some());
        self.anchor = self.caret;
        self.error = None;
        true
    }

    // Returns whether the edit changes the state recorded on disk.
    pub fn act(&mut self, key: Key) -> bool {
        let (start, end) = self.selection();
        match key {
            Key::Character(value) => {
                let Some(value) = normalize(value) else {
                    return false;
                };
                if self.input.len() - (end - start) >= MAX_CHARS {
                    return false;
                }
                self.edit(start, end, Some(value))
            }
            Key::Backspace => self.edit(
                if start == end {
                    start.saturating_sub(1)
                } else {
                    start
                },
                end,
                None,
            ),
            Key::Delete => self.edit(
                start,
                if start == end {
                    (end + 1).min(self.input.len())
                } else {
                    end
                },
                None,
            ),
            Key::Clear => {
                let changed = !self.input.is_empty() || self.last.is_some();
                *self = Self::default();
                changed
            }
            Key::Equals => match evaluate(&self.input) {
                Ok(value) => {
                    self.last = Some((self.input.iter().collect(), value));
                    self.error = None;
                    true
                }
                Err(error) => {
                    self.error = Some(error);
                    false
                }
            },
            Key::SelectAll => {
                self.anchor = 0;
                self.caret = self.input.len();
                false
            }
            Key::Move(direction, extend) => {
                self.caret = match direction {
                    Direction::Left if !extend && start != end => start,
                    Direction::Right if !extend && start != end => end,
                    Direction::Left => self.caret.saturating_sub(1),
                    Direction::Right => (self.caret + 1).min(self.input.len()),
                    Direction::Home => 0,
                    Direction::End => self.input.len(),
                };
                if !extend {
                    self.end_selection();
                }
                false
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseError {
    Empty,
    Syntax,
    Parenthesis,
    TooLong,
    Zero,
    Range,
}

impl ParseError {
    fn message(self) -> &'static str {
        match self {
            Self::Empty => "先输入一个算式",
            Self::Syntax => "请检查数字和运算符",
            Self::Parenthesis => "请补齐括号",
            Self::TooLong => "表达式过长或括号层数过多",
            Self::Zero => "不能除以零",
            Self::Range => "计算结果超出范围",
        }
    }
}

type Number = std::result::Result<f64, ParseError>;

struct Parser<'a> {
    chars: &'a [char],
    at: usize,
    terms: u8,
}

fn bounded(value: f64) -> Number {
    if value.is_finite() && value.abs() <= 1e100 {
        Ok(value)
    } else {
        Err(ParseError::Range)
    }
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        while self.chars.get(self.at) == Some(&' ') {
            self.at += 1;
        }
        self.chars.get(self.at).copied()
    }

    fn expression(&mut self, depth: u8) -> Number {
        let mut value = self.product(depth)?;
        while let Some(op @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let right = self.product(depth)?;
            value = bounded(if op == '+' {
                value + right
            } else {
                value - right
            })?;
        }
        Ok(value)
    }

    fn product(&mut self, depth: u8) -> Number {
        let mut value = self.primary(depth)?;
        while let Some(op @ ('×' | '÷')) = self.peek() {
            self.at += 1;
            let right = self.primary(depth)?;
            if op == '÷' && right == 0. {
                return Err(ParseError::Zero);
            }
            value = bounded(if op == '×' {
                value * right
            } else {
                value / right
            })?;
        }
        Ok(value)
    }

    fn primary(&mut self, depth: u8) -> Number {
        self.terms += 1;
        if depth >= MAX_DEPTH || self.terms > MAX_TERMS {
            return Err(ParseError::TooLong);
        }
        match self.peek() {
            Some(sign @ ('+' | '-')) => {
                self.at += 1;
                let signed = self.primary(depth + 1)?;
                bounded(if sign == '-' { -signed } else { signed })
            }
            Some('(') => {
                self.at += 1;
                let inside = self.expression(depth + 1)?;
                if self.peek() != Some(')') {
                    return Err(ParseError::Parenthesis);
                }
                self.at += 1;
                Ok(inside)
            }
            _ => self.decimal(),
        }
    }

    fn decimal(&mut self) -> Number {
        let start = self.at;
        self.digits();
        if self.chars.get(self.at) == Some(&'.') {
            self.at += 1;
            self.digits();
        }
        let text: String = self.chars[start..self.at].iter().collect();
        bounded(text.parse().map_err(|_| ParseError::Syntax)?)
    }

    fn digits(&mut self) {
        while self.chars.get(self.at).is_some_and(char::is_ascii_digit) {
            self.at += 1;
        }
    }
}

fn evaluate(chars: &[char]) -> std::result::Result<String, ParseError> {
    let mut parser = Parser {
        chars,
        at: 0,
        terms: 0,
    };
    if parser.peek().is_none() {
        return Err(ParseError::Empty);
    }
    let value = parser.expression(0)?;
    if parser.peek().is_some() {
        return Err(ParseError::Syntax);
    }
    if value == 0. {
        return Ok("0".into());
    }
    let scientific = format!("{value:.11e}");
    let rounded: f64 = scientific.parse().map_err(|_| ParseError::Range)?;
    if (1e-6..1e21).contains(&rounded.abs()) {
        return Ok(rounded.to_string());
    }
    let (decimal, exponent) = scientific.split_once('e').ok_or(ParseError::Range)?;
    let exponent = exponent.parse::<i32>().map_err(|_| ParseError::Range)?;
    Ok(format!(
        "{}e{exponent:+}",
        decimal.trim_end_matches('0').trim_end_matches('.')
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calculate(input: &str) -> std::result::Result<String, ParseError> {
        evaluate(&read_expression(input).ok_or(ParseError::Syntax)?)
    }

    #[test]
    fn follows_shell_shelf_calculator_precedence_and_precision() {
        for (source, answer) in [
            ("3+4*5", "23"),
            ("(3+4) × 5", "35"),
            ("-1.5÷(.5+1)", "-1"),
            ("0.1+0.2", "0.3"),
            ("1/3", "0.333333333333"),
            ("６（２）", ""),
            ("−(２+３)", "-5"),
            ("1/20000000", "5e-8"),
        ] {
            if answer.is_empty() {
                assert!(calculate(source).is_err());
            } else {
                assert_eq!(calculate(source).unwrap(), answer);
            }
        }
        assert_eq!(calculate("2/(-0)"), Err(ParseError::Zero));
        assert_eq!(calculate("(1+2"), Err(ParseError::Parenthesis));
        assert_eq!(calculate("Infinity"), Err(ParseError::Syntax));
        assert_eq!(
            calculate(&format!("{}1{}", "(".repeat(21), ")".repeat(21))),
            Err(ParseError::TooLong)
        );
        assert_eq!(calculate(&"9".repeat(111)), Err(ParseError::Range));
    }

    #[test]
    fn buttons_keyboard_selection_and_last_result_share_one_view() -> Result<()> {
        let mut model = Calculator::default();
        for command in [708, 718, 713, 719] {
            model.act(Key::button(command).unwrap());
        }
        assert_eq!(model.view(true).result, "6");
        model.act(Key::Move(Direction::Home, false));
        model.act(Key::Delete);
        model.act(Key::Character('8'));
        model.act(Key::Move(Direction::End, false));
        model.act(Key::Move(Direction::Left, true));
        model.act(Key::Backspace);
        model.act(Key::Character('9'));
        assert_eq!(model.view(true).expression, "8+9");
        model.act(Key::Equals);
        model.act(Key::Character('×'));
        let storage = tempfile::tempdir()?;
        model.save(storage.path())?;
        let mut restarted = Calculator::load(storage.path());
        assert_eq!(restarted.view(false).expression, "8+9×");
        assert_eq!(restarted.view(false).result, "17");
        assert!(!restarted.act(Key::Equals));
        assert!(restarted.view(true).error);
        restarted.act(Key::Clear);
        assert_eq!(restarted.view(false), View::default());
        Ok(())
    }
}
