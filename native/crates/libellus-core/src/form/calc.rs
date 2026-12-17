//! FR-104: Acrobat's simplified field notation as an expression evaluator.
//!
//! This is a parser and an evaluator, not a script engine. The only functions
//! it knows are the names in [`CALC_FUNCTIONS`]; anything else is refused with
//! a code that names the function. The evaluator produces a number, the caller
//! writes it to `/V`, and [`to_javascript`] renders the same expression as the
//! `/AA /C` action other readers recalculate from. Nothing here executes a
//! string that arrived in a document: `/AA` actions are preserved untouched
//! and never read.

use crate::error::{CoreError, CoreResult, ErrorCode};

/// The only function names a notation may call. The list is the whitelist.
pub const CALC_FUNCTIONS: [&str; 6] = ["SUM", "AVG", "MIN", "MAX", "ABS", "ROUND"];

pub const CALC_LIMITATION: &str = "Libellus evaluates the notation itself and writes /V plus an /AA /C action it generated. It never executes an /AA action that arrived in a document; another reader's script is preserved, its stored /V is shown, and nothing is run.";

#[derive(Debug, Clone, PartialEq)]
pub enum CalcRefusal {
    InvalidAssignment,
    EmptyExpression,
    UnknownFunction { name: String },
    WrongArity { name: String, expected: &'static str },
    UnknownField { name: String },
    NotNumeric { name: String, value: String },
    DivisionByZero,
    NotFinite,
    UnexpectedCharacter { ch: char, at: usize },
    UnexpectedEnd,
    UnexpectedToken { token: String },
}

impl CalcRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidAssignment => "calc_invalid_assignment",
            Self::EmptyExpression => "calc_empty_expression",
            Self::UnknownFunction { .. } => "calc_unknown_function",
            Self::WrongArity { .. } => "calc_wrong_arity",
            Self::UnknownField { .. } => "calc_unknown_field",
            Self::NotNumeric { .. } => "calc_not_numeric",
            Self::DivisionByZero => "calc_division_by_zero",
            Self::NotFinite => "calc_not_finite",
            Self::UnexpectedCharacter { .. } => "calc_unexpected_character",
            Self::UnexpectedEnd => "calc_unexpected_end",
            Self::UnexpectedToken { .. } => "calc_unexpected_token",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::InvalidAssignment => {
                "A calculation is written target=expression, such as total=A+B.".to_string()
            }
            Self::EmptyExpression => "The calculation has no expression after the `=`.".to_string(),
            Self::UnknownFunction { name } => format!(
                "The function `{name}` is not in the whitelist ({}).",
                CALC_FUNCTIONS.join(", ")
            ),
            Self::WrongArity { name, expected } => {
                format!("The function `{name}` takes {expected}.")
            }
            Self::UnknownField { name } => {
                format!("No field named `{name}` exists in this document.")
            }
            Self::NotNumeric { name, value } => format!(
                "Field `{name}` holds `{value}`, which is not a number, so the calculation was refused."
            ),
            Self::DivisionByZero => "The calculation divides by zero.".to_string(),
            Self::NotFinite => "The calculation produced a value that is not finite.".to_string(),
            Self::UnexpectedCharacter { ch, at } => {
                format!("Unexpected character `{ch}` at position {at}.")
            }
            Self::UnexpectedEnd => "The expression ends before it is complete.".to_string(),
            Self::UnexpectedToken { token } => {
                format!("Unexpected token `{token}` in the expression.")
            }
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
}

impl BinaryOp {
    fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f64),
    Field(String),
    Neg(Box<Expr>),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
}

/// Splits `target=expression` and parses the expression.
pub fn parse_assignment(notation: &str) -> CoreResult<(String, Expr)> {
    let Some((target, expression)) = notation.split_once('=') else {
        return Err(CalcRefusal::InvalidAssignment.error());
    };
    let target = target.trim();
    if target.is_empty() || !is_identifier(target) {
        return Err(CalcRefusal::InvalidAssignment.error());
    }
    let expr = parse(expression)?;
    Ok((target.to_string(), expr))
}

/// Parses one expression. The leading `=` of simplified field notation is
/// optional here because [`parse_assignment`] has already consumed it.
pub fn parse(text: &str) -> CoreResult<Expr> {
    let tokens = tokenize(text)?;
    if tokens.is_empty() {
        return Err(CalcRefusal::EmptyExpression.error());
    }
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.expression()?;
    if let Some(token) = parser.tokens.get(parser.at) {
        return Err(CalcRefusal::UnexpectedToken {
            token: token.describe(),
        }
        .error());
    }
    Ok(expr)
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Open,
    Close,
    Comma,
}

impl Token {
    fn describe(&self) -> String {
        match self {
            Self::Number(value) => value.to_string(),
            Self::Ident(name) => name.clone(),
            Self::Plus => "+".to_string(),
            Self::Minus => "-".to_string(),
            Self::Star => "*".to_string(),
            Self::Slash => "/".to_string(),
            Self::Open => "(".to_string(),
            Self::Close => ")".to_string(),
            Self::Comma => ",".to_string(),
        }
    }
}

fn tokenize(text: &str) -> CoreResult<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0usize;
    while at < chars.len() {
        let ch = chars[at];
        if ch.is_whitespace() {
            at += 1;
            continue;
        }
        match ch {
            '+' => {
                tokens.push(Token::Plus);
                at += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                at += 1;
            }
            '*' => {
                tokens.push(Token::Star);
                at += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                at += 1;
            }
            '(' => {
                tokens.push(Token::Open);
                at += 1;
            }
            ')' => {
                tokens.push(Token::Close);
                at += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                at += 1;
            }
            _ if ch.is_ascii_digit() || ch == '.' => {
                let start = at;
                while at < chars.len()
                    && (chars[at].is_ascii_digit() || chars[at] == '.')
                {
                    at += 1;
                }
                let raw: String = chars[start..at].iter().collect();
                let value = raw.parse::<f64>().map_err(|_| {
                    CalcRefusal::UnexpectedCharacter {
                        ch: raw.chars().next().unwrap_or('?'),
                        at: start,
                    }
                    .error()
                })?;
                tokens.push(Token::Number(value));
            }
            _ if ch.is_ascii_alphabetic() || ch == '_' => {
                let start = at;
                while at < chars.len()
                    && (chars[at].is_ascii_alphanumeric()
                        || chars[at] == '_'
                        || chars[at] == '.')
                {
                    at += 1;
                }
                tokens.push(Token::Ident(chars[start..at].iter().collect()));
            }
            _ => {
                return Err(CalcRefusal::UnexpectedCharacter { ch, at }.error());
            }
        }
    }
    Ok(tokens)
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(ch) if ch.is_ascii_alphabetic() || ch == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        if token.is_some() {
            self.at += 1;
        }
        token
    }

    fn expression(&mut self) -> CoreResult<Expr> {
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Some(Token::Plus) => BinaryOp::Add,
                Some(Token::Minus) => BinaryOp::Sub,
                _ => break,
            };
            self.at += 1;
            let right = self.term()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn term(&mut self) -> CoreResult<Expr> {
        let mut left = self.factor()?;
        loop {
            let op = match self.peek() {
                Some(Token::Star) => BinaryOp::Mul,
                Some(Token::Slash) => BinaryOp::Div,
                _ => break,
            };
            self.at += 1;
            let right = self.factor()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn factor(&mut self) -> CoreResult<Expr> {
        match self.next() {
            Some(Token::Minus) => {
                let inner = self.factor()?;
                Ok(Expr::Neg(Box::new(inner)))
            }
            Some(Token::Plus) => self.factor(),
            Some(Token::Number(value)) => Ok(Expr::Number(value)),
            Some(Token::Open) => {
                let inner = self.expression()?;
                match self.next() {
                    Some(Token::Close) => Ok(inner),
                    _ => Err(CalcRefusal::UnexpectedEnd.error()),
                }
            }
            Some(Token::Ident(name)) => {
                if matches!(self.peek(), Some(Token::Open)) {
                    self.at += 1;
                    let mut args = Vec::new();
                    if matches!(self.peek(), Some(Token::Close)) {
                        self.at += 1;
                    } else {
                        loop {
                            args.push(self.expression()?);
                            match self.next() {
                                Some(Token::Comma) => continue,
                                Some(Token::Close) => break,
                                _ => return Err(CalcRefusal::UnexpectedEnd.error()),
                            }
                        }
                    }
                    let upper = name.to_ascii_uppercase();
                    if !CALC_FUNCTIONS.contains(&upper.as_str()) {
                        return Err(CalcRefusal::UnknownFunction { name }.error());
                    }
                    check_arity(&upper, args.len())?;
                    Ok(Expr::Call { name: upper, args })
                } else {
                    Ok(Expr::Field(name))
                }
            }
            Some(token) => Err(CalcRefusal::UnexpectedToken {
                token: token.describe(),
            }
            .error()),
            None => Err(CalcRefusal::UnexpectedEnd.error()),
        }
    }
}

fn check_arity(name: &str, count: usize) -> CoreResult<()> {
    let ok = match name {
        "SUM" | "AVG" | "MIN" | "MAX" => count >= 1,
        "ABS" => count == 1,
        "ROUND" => count == 1 || count == 2,
        _ => false,
    };
    if ok {
        return Ok(());
    }
    let expected = match name {
        "ABS" => "one argument",
        "ROUND" => "one value and an optional digit count",
        _ => "at least one argument",
    };
    Err(CalcRefusal::WrongArity {
        name: name.to_string(),
        expected,
    }
    .error())
}

/// Evaluates an expression over field values. An empty value counts as zero,
/// which is what Acrobat's own simplified notation does; a non-empty value that
/// is not a number is refused rather than guessed at.
pub fn evaluate(expr: &Expr, values: &std::collections::BTreeMap<String, String>) -> CoreResult<f64> {
    let value = eval(expr, values)?;
    if !value.is_finite() {
        return Err(CalcRefusal::NotFinite.error());
    }
    Ok(value)
}

fn eval(expr: &Expr, values: &std::collections::BTreeMap<String, String>) -> CoreResult<f64> {
    match expr {
        Expr::Number(value) => Ok(*value),
        Expr::Field(name) => field_number(name, values),
        Expr::Neg(inner) => Ok(-eval(inner, values)?),
        Expr::Binary { op, left, right } => {
            let a = eval(left, values)?;
            let b = eval(right, values)?;
            match op {
                BinaryOp::Add => Ok(a + b),
                BinaryOp::Sub => Ok(a - b),
                BinaryOp::Mul => Ok(a * b),
                BinaryOp::Div => {
                    if b == 0.0 {
                        return Err(CalcRefusal::DivisionByZero.error());
                    }
                    Ok(a / b)
                }
            }
        }
        Expr::Call { name, args } => {
            let mut numbers = Vec::with_capacity(args.len());
            for arg in args {
                numbers.push(eval(arg, values)?);
            }
            match name.as_str() {
                "SUM" => Ok(numbers.iter().sum()),
                "AVG" => Ok(numbers.iter().sum::<f64>() / numbers.len() as f64),
                "MIN" => Ok(numbers.iter().copied().fold(f64::INFINITY, f64::min)),
                "MAX" => Ok(numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
                "ABS" => Ok(numbers[0].abs()),
                "ROUND" => {
                    let digits = if numbers.len() == 2 {
                        numbers[1].round() as i32
                    } else {
                        0
                    };
                    let factor = 10f64.powi(digits);
                    Ok((numbers[0] * factor).round() / factor)
                }
                _ => Err(CalcRefusal::UnknownFunction { name: name.clone() }.error()),
            }
        }
    }
}

fn field_number(
    name: &str,
    values: &std::collections::BTreeMap<String, String>,
) -> CoreResult<f64> {
    let raw = values
        .get(name)
        .ok_or_else(|| CalcRefusal::UnknownField { name: name.to_string() }.error())?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(0.0);
    }
    trimmed.parse::<f64>().map_err(|_| {
        CalcRefusal::NotNumeric {
            name: name.to_string(),
            value: raw.clone(),
        }
        .error()
    })
}

/// Renders the expression as the JavaScript body written to `/AA /C`.
///
/// Only the whitelisted functions reach this, so the emitted text is built
/// from the AST and never copies caller text into code.
pub fn to_javascript(expr: &Expr) -> String {
    format!("event.value = {};", js_expr(expr))
}

fn js_expr(expr: &Expr) -> String {
    match expr {
        Expr::Number(value) => format_number(*value),
        Expr::Field(name) => format!("this.getField(\"{}\").value", escape_js(name)),
        Expr::Neg(inner) => format!("(-{})", js_expr(inner)),
        Expr::Binary { op, left, right } => {
            format!("({} {} {})", js_expr(left), op.symbol(), js_expr(right))
        }
        Expr::Call { name, args } => match name.as_str() {
            "SUM" => format!(
                "({})",
                args.iter().map(js_expr).collect::<Vec<_>>().join(" + ")
            ),
            "AVG" => format!(
                "(({}) / {})",
                args.iter().map(js_expr).collect::<Vec<_>>().join(" + "),
                args.len()
            ),
            "MIN" => format!(
                "Math.min({})",
                args.iter().map(js_expr).collect::<Vec<_>>().join(", ")
            ),
            "MAX" => format!(
                "Math.max({})",
                args.iter().map(js_expr).collect::<Vec<_>>().join(", ")
            ),
            "ABS" => format!("Math.abs({})", js_expr(&args[0])),
            "ROUND" => {
                if args.len() == 2 {
                    format!(
                        "(function(){{var f=Math.pow(10,{});return Math.round({}*f)/f;}})()",
                        js_expr(&args[1]),
                        js_expr(&args[0])
                    )
                } else {
                    format!("Math.round({})", js_expr(&args[0]))
                }
            }
            _ => "0".to_string(),
        },
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn escape_js(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn values() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("A".to_string(), "10".to_string()),
            ("B".to_string(), "5".to_string()),
            ("C".to_string(), String::new()),
        ])
    }

    #[test]
    fn an_assignment_parses_and_evaluates() {
        let (target, expr) = parse_assignment("total=A+B*2").expect("parsed");
        assert_eq!(target, "total");
        assert_eq!(evaluate(&expr, &values()).ok(), Some(20.0));
    }

    #[test]
    fn sum_and_round_are_whitelisted_and_evaluate() {
        let (_, expr) = parse_assignment("t=ROUND(SUM(A,B,C)/3, 1)").expect("parsed");
        assert_eq!(evaluate(&expr, &values()).ok(), Some(5.0));
    }

    #[test]
    fn an_empty_field_counts_as_zero() {
        let (_, expr) = parse_assignment("t=A+C").expect("parsed");
        assert_eq!(evaluate(&expr, &values()).ok(), Some(10.0));
    }

    #[test]
    fn an_unknown_function_is_refused_and_named() {
        let error = parse_assignment("t=EVAL(A)").expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("calc_unknown_function"));
        assert!(error.message.contains("EVAL"));
    }

    #[test]
    fn an_unknown_field_is_refused_and_named() {
        let (_, expr) = parse_assignment("t=A+Z").expect("parsed");
        let error = evaluate(&expr, &values()).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("calc_unknown_field"));
        assert!(error.message.contains("Z"));
    }

    #[test]
    fn division_by_zero_is_refused() {
        let (_, expr) = parse_assignment("t=A/0").expect("parsed");
        let error = evaluate(&expr, &values()).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("calc_division_by_zero"));
    }

    #[test]
    fn a_non_numeric_field_is_refused() {
        let mut map = values();
        map.insert("A".to_string(), "abc".to_string());
        let (_, expr) = parse_assignment("t=A+1").expect("parsed");
        let error = evaluate(&expr, &map).expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("calc_not_numeric"));
    }

    #[test]
    fn the_javascript_rendering_references_fields_by_name() {
        let (_, expr) = parse_assignment("t=A*B+SUM(A,B)").expect("parsed");
        let js = to_javascript(&expr);
        assert!(js.starts_with("event.value = "), "{js}");
        assert!(js.contains("this.getField(\"A\").value"), "{js}");
        assert!(js.contains("this.getField(\"B\").value"), "{js}");
    }
}
