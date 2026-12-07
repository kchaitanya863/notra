//! Recursive-descent Notion-style Formula Parser & Evaluator.
//!
//! Supports expressions such as:
//! - `prop("Points") * 2`
//! - `if(prop("Done"), "Shipped", "In Flight")`
//! - `concat(prop("Status"), " — ", format(prop("Progress")), "%")`
//! - `round(prop("Spent") / prop("Budget") * 100)`

use crate::error::{NotraError, Result};
use crate::model::{PropertySchema, PropertyValue};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum FormulaValue {
    Number(f64),
    Text(String),
    Bool(bool),
    Empty,
}

impl FormulaValue {
    pub fn to_property_value(self) -> PropertyValue {
        match self {
            FormulaValue::Number(n) => PropertyValue::Number(n),
            FormulaValue::Text(s) => PropertyValue::Text(s),
            FormulaValue::Bool(b) => PropertyValue::Checkbox(b),
            FormulaValue::Empty => PropertyValue::Empty,
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            FormulaValue::Bool(b) => *b,
            FormulaValue::Number(n) => *n != 0.0 && !n.is_nan(),
            FormulaValue::Text(s) => !s.is_empty() && s != "false",
            FormulaValue::Empty => false,
        }
    }

    pub fn as_number(&self) -> f64 {
        match self {
            FormulaValue::Number(n) => *n,
            FormulaValue::Bool(b) => if *b { 1.0 } else { 0.0 },
            FormulaValue::Text(s) => s.trim().parse::<f64>().unwrap_or(0.0),
            FormulaValue::Empty => 0.0,
        }
    }

    pub fn as_text(&self) -> String {
        match self {
            FormulaValue::Text(s) => s.clone(),
            FormulaValue::Number(n) => {
                if n.fract() == 0.0 {
                    format!("{}", *n as i64)
                } else {
                    format!("{:.2}", n)
                }
            }
            FormulaValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            FormulaValue::Empty => String::new(),
        }
    }

    pub fn from_property_value(val: &PropertyValue) -> Self {
        match val {
            PropertyValue::Number(n) => FormulaValue::Number(*n),
            PropertyValue::Checkbox(b) => FormulaValue::Bool(*b),
            PropertyValue::Empty => FormulaValue::Empty,
            other => {
                let s = other.as_text();
                if s.is_empty() {
                    FormulaValue::Empty
                } else {
                    FormulaValue::Text(s)
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    String(String),
    Ident(String),
    LParen,
    RParen,
    Comma,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
    Bang,
}

fn tokenize(input: &str) -> Result<Vec<Token>> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != quote {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    match chars[i] {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        other => s.push(other),
                    }
                } else {
                    s.push(chars[i]);
                }
                i += 1;
            }
            if i >= chars.len() {
                return Err(NotraError::Formula("Unterminated string literal".into()));
            }
            i += 1;
            tokens.push(Token::String(s));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num_str: String = chars[start..i].iter().collect();
            let n = num_str
                .parse::<f64>()
                .map_err(|_| NotraError::Formula(format!("Invalid number: {num_str}")))?;
            tokens.push(Token::Number(n));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            tokens.push(Token::Ident(ident));
            continue;
        }
        let next = chars.get(i + 1).copied();
        match (c, next) {
            ('=', Some('=')) => {
                tokens.push(Token::EqEq);
                i += 2;
            }
            ('!', Some('=')) => {
                tokens.push(Token::NotEq);
                i += 2;
            }
            ('<', Some('=')) => {
                tokens.push(Token::LtEq);
                i += 2;
            }
            ('>', Some('=')) => {
                tokens.push(Token::GtEq);
                i += 2;
            }
            ('&', Some('&')) => {
                tokens.push(Token::AndAnd);
                i += 2;
            }
            ('|', Some('|')) => {
                tokens.push(Token::OrOr);
                i += 2;
            }
            ('(', _) => {
                tokens.push(Token::LParen);
                i += 1;
            }
            (')', _) => {
                tokens.push(Token::RParen);
                i += 1;
            }
            (',', _) => {
                tokens.push(Token::Comma);
                i += 1;
            }
            ('+', _) => {
                tokens.push(Token::Plus);
                i += 1;
            }
            ('-', _) => {
                tokens.push(Token::Minus);
                i += 1;
            }
            ('*', _) => {
                tokens.push(Token::Star);
                i += 1;
            }
            ('/', _) => {
                tokens.push(Token::Slash);
                i += 1;
            }
            ('%', _) => {
                tokens.push(Token::Percent);
                i += 1;
            }
            ('<', _) => {
                tokens.push(Token::Lt);
                i += 1;
            }
            ('>', _) => {
                tokens.push(Token::Gt);
                i += 1;
            }
            ('!', _) => {
                tokens.push(Token::Bang);
                i += 1;
            }
            _ => {
                return Err(NotraError::Formula(format!(
                    "Unexpected character '{c}' in formula"
                )));
            }
        }
    }
    Ok(tokens)
}

#[derive(Debug, Clone)]
enum Expr {
    Literal(FormulaValue),
    Call(String, Vec<Expr>),
    UnaryNot(Box<Expr>),
    UnaryNeg(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, Copy)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let t = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(t)
        } else {
            None
        }
    }

    fn parse_expr(&mut self) -> Result<Expr> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Token::OrOr)) {
            self.next();
            let rhs = self.parse_and()?;
            lhs = Expr::Binary(BinOp::Or, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr> {
        let mut lhs = self.parse_equality()?;
        while matches!(self.peek(), Some(Token::AndAnd)) {
            self.next();
            let rhs = self.parse_equality()?;
            lhs = Expr::Binary(BinOp::And, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_equality(&mut self) -> Result<Expr> {
        let mut lhs = self.parse_comparison()?;
        loop {
            let op = match self.peek() {
                Some(Token::EqEq) => BinOp::Eq,
                Some(Token::NotEq) => BinOp::Ne,
                _ => break,
            };
            self.next();
            let rhs = self.parse_comparison()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_comparison(&mut self) -> Result<Expr> {
        let mut lhs = self.parse_term()?;
        loop {
            let op = match self.peek() {
                Some(Token::Lt) => BinOp::Lt,
                Some(Token::LtEq) => BinOp::Le,
                Some(Token::Gt) => BinOp::Gt,
                Some(Token::GtEq) => BinOp::Ge,
                _ => break,
            };
            self.next();
            let rhs = self.parse_term()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_term(&mut self) -> Result<Expr> {
        let mut lhs = self.parse_factor()?;
        loop {
            let op = match self.peek() {
                Some(Token::Plus) => BinOp::Add,
                Some(Token::Minus) => BinOp::Sub,
                _ => break,
            };
            self.next();
            let rhs = self.parse_factor()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_factor(&mut self) -> Result<Expr> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Some(Token::Star) => BinOp::Mul,
                Some(Token::Slash) => BinOp::Div,
                Some(Token::Percent) => BinOp::Rem,
                _ => break,
            };
            self.next();
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr> {
        match self.peek() {
            Some(Token::Bang) => {
                self.next();
                Ok(Expr::UnaryNot(Box::new(self.parse_unary()?)))
            }
            Some(Token::Minus) => {
                self.next();
                Ok(Expr::UnaryNeg(Box::new(self.parse_unary()?)))
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr> {
        match self.next() {
            Some(Token::Number(n)) => Ok(Expr::Literal(FormulaValue::Number(n))),
            Some(Token::String(s)) => Ok(Expr::Literal(FormulaValue::Text(s))),
            Some(Token::Ident(name)) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next(); // consume '('
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_expr()?);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if !matches!(self.next(), Some(Token::RParen)) {
                        return Err(NotraError::Formula("Expected ')' after arguments".into()));
                    }
                    Ok(Expr::Call(name, args))
                } else {
                    match name.as_str() {
                        "true" => Ok(Expr::Literal(FormulaValue::Bool(true))),
                        "false" => Ok(Expr::Literal(FormulaValue::Bool(false))),
                        "null" | "empty" => Ok(Expr::Literal(FormulaValue::Empty)),
                        _ => Ok(Expr::Call("prop".into(), vec![Expr::Literal(FormulaValue::Text(name))])),
                    }
                }
            }
            Some(Token::LParen) => {
                let expr = self.parse_expr()?;
                if !matches!(self.next(), Some(Token::RParen)) {
                    return Err(NotraError::Formula("Expected ')'".into()));
                }
                Ok(expr)
            }
            other => Err(NotraError::Formula(format!(
                "Unexpected token in formula: {other:?}"
            ))),
        }
    }
}

pub fn evaluate_formula(
    expression: &str,
    schema: &[PropertySchema],
    values: &BTreeMap<String, PropertyValue>,
) -> Result<PropertyValue> {
    if expression.trim().is_empty() {
        return Ok(PropertyValue::Empty);
    }
    let tokens = tokenize(expression)?;
    if tokens.is_empty() {
        return Ok(PropertyValue::Empty);
    }
    let mut parser = Parser { tokens, pos: 0 };
    let ast = parser.parse_expr()?;
    let val = eval_expr(&ast, schema, values)?;
    Ok(val.to_property_value())
}

fn eval_expr(
    expr: &Expr,
    schema: &[PropertySchema],
    values: &BTreeMap<String, PropertyValue>,
) -> Result<FormulaValue> {
    match expr {
        Expr::Literal(v) => Ok(v.clone()),
        Expr::UnaryNot(inner) => Ok(FormulaValue::Bool(!eval_expr(inner, schema, values)?.as_bool())),
        Expr::UnaryNeg(inner) => Ok(FormulaValue::Number(-eval_expr(inner, schema, values)?.as_number())),
        Expr::Binary(op, l, r) => {
            let lv = eval_expr(l, schema, values)?;
            let rv = eval_expr(r, schema, values)?;
            Ok(match op {
                BinOp::Add => match (&lv, &rv) {
                    (FormulaValue::Text(_), _) | (_, FormulaValue::Text(_)) => {
                        FormulaValue::Text(format!("{}{}", lv.as_text(), rv.as_text()))
                    }
                    _ => FormulaValue::Number(lv.as_number() + rv.as_number()),
                },
                BinOp::Sub => FormulaValue::Number(lv.as_number() - rv.as_number()),
                BinOp::Mul => FormulaValue::Number(lv.as_number() * rv.as_number()),
                BinOp::Div => {
                    let denom = rv.as_number();
                    if denom == 0.0 {
                        FormulaValue::Number(0.0)
                    } else {
                        FormulaValue::Number(lv.as_number() / denom)
                    }
                }
                BinOp::Rem => {
                    let denom = rv.as_number();
                    if denom == 0.0 {
                        FormulaValue::Number(0.0)
                    } else {
                        FormulaValue::Number(lv.as_number() % denom)
                    }
                }
                BinOp::Eq => FormulaValue::Bool(values_equal(&lv, &rv)),
                BinOp::Ne => FormulaValue::Bool(!values_equal(&lv, &rv)),
                BinOp::Lt => FormulaValue::Bool(lv.as_number() < rv.as_number()),
                BinOp::Le => FormulaValue::Bool(lv.as_number() <= rv.as_number()),
                BinOp::Gt => FormulaValue::Bool(lv.as_number() > rv.as_number()),
                BinOp::Ge => FormulaValue::Bool(lv.as_number() >= rv.as_number()),
                BinOp::And => FormulaValue::Bool(lv.as_bool() && rv.as_bool()),
                BinOp::Or => FormulaValue::Bool(lv.as_bool() || rv.as_bool()),
            })
        }
        Expr::Call(name, args) => eval_call(name, args, schema, values),
    }
}

fn values_equal(a: &FormulaValue, b: &FormulaValue) -> bool {
    match (a, b) {
        (FormulaValue::Number(x), FormulaValue::Number(y)) => (x - y).abs() < f64::EPSILON,
        (FormulaValue::Bool(x), FormulaValue::Bool(y)) => x == y,
        (FormulaValue::Empty, FormulaValue::Empty) => true,
        _ => a.as_text() == b.as_text(),
    }
}

fn eval_call(
    name: &str,
    args: &[Expr],
    schema: &[PropertySchema],
    values: &BTreeMap<String, PropertyValue>,
) -> Result<FormulaValue> {
    match name.to_lowercase().as_str() {
        "prop" => {
            let key = args
                .first()
                .ok_or_else(|| NotraError::Formula("prop() expects 1 argument".into()))?;
            let key_str = eval_expr(key, schema, values)?.as_text();
            // Lookup by property ID or property display Name (case-insensitive)
            if let Some(v) = values.get(&key_str) {
                return Ok(FormulaValue::from_property_value(v));
            }
            if let Some(prop_schema) = schema
                .iter()
                .find(|p| p.id == key_str || p.name.eq_ignore_ascii_case(&key_str))
            {
                if let Some(v) = values.get(&prop_schema.id) {
                    return Ok(FormulaValue::from_property_value(v));
                }
            }
            Ok(FormulaValue::Empty)
        }
        "if" => {
            if args.len() != 3 {
                return Err(NotraError::Formula("if() expects 3 arguments".into()));
            }
            if eval_expr(&args[0], schema, values)?.as_bool() {
                eval_expr(&args[1], schema, values)
            } else {
                eval_expr(&args[2], schema, values)
            }
        }
        "concat" => {
            let mut out = String::new();
            for a in args {
                out.push_str(&eval_expr(a, schema, values)?.as_text());
            }
            Ok(FormulaValue::Text(out))
        }
        "format" => {
            let v = args
                .first()
                .map(|a| eval_expr(a, schema, values))
                .transpose()?
                .unwrap_or(FormulaValue::Empty);
            Ok(FormulaValue::Text(v.as_text()))
        }
        "length" => {
            let v = args
                .first()
                .map(|a| eval_expr(a, schema, values))
                .transpose()?
                .unwrap_or(FormulaValue::Empty);
            Ok(FormulaValue::Number(v.as_text().chars().count() as f64))
        }
        "upper" => {
            let v = eval_single(args, schema, values)?;
            Ok(FormulaValue::Text(v.as_text().to_uppercase()))
        }
        "lower" => {
            let v = eval_single(args, schema, values)?;
            Ok(FormulaValue::Text(v.as_text().to_lowercase()))
        }
        "trim" => {
            let v = eval_single(args, schema, values)?;
            Ok(FormulaValue::Text(v.as_text().trim().to_string()))
        }
        "contains" => {
            if args.len() != 2 {
                return Err(NotraError::Formula("contains() expects 2 arguments".into()));
            }
            let hay = eval_expr(&args[0], schema, values)?.as_text();
            let needle = eval_expr(&args[1], schema, values)?.as_text();
            Ok(FormulaValue::Bool(hay.contains(&needle)))
        }
        "replace" => {
            if args.len() != 3 {
                return Err(NotraError::Formula("replace() expects 3 arguments".into()));
            }
            let s = eval_expr(&args[0], schema, values)?.as_text();
            let from = eval_expr(&args[1], schema, values)?.as_text();
            let to = eval_expr(&args[2], schema, values)?.as_text();
            Ok(FormulaValue::Text(s.replace(&from, &to)))
        }
        "round" => Ok(FormulaValue::Number(eval_single(args, schema, values)?.as_number().round())),
        "floor" => Ok(FormulaValue::Number(eval_single(args, schema, values)?.as_number().floor())),
        "ceil" => Ok(FormulaValue::Number(eval_single(args, schema, values)?.as_number().ceil())),
        "abs" => Ok(FormulaValue::Number(eval_single(args, schema, values)?.as_number().abs())),
        "tonumber" => Ok(FormulaValue::Number(eval_single(args, schema, values)?.as_number())),
        "empty" => {
            let v = eval_single(args, schema, values)?;
            let is_empty = match v {
                FormulaValue::Empty => true,
                FormulaValue::Text(s) => s.trim().is_empty(),
                _ => false,
            };
            Ok(FormulaValue::Bool(is_empty))
        }
        "min" => {
            let mut m = f64::INFINITY;
            for a in args {
                m = m.min(eval_expr(a, schema, values)?.as_number());
            }
            Ok(FormulaValue::Number(if m.is_infinite() { 0.0 } else { m }))
        }
        "max" => {
            let mut m = f64::NEG_INFINITY;
            for a in args {
                m = m.max(eval_expr(a, schema, values)?.as_number());
            }
            Ok(FormulaValue::Number(if m.is_infinite() { 0.0 } else { m }))
        }
        other => Err(NotraError::Formula(format!("Unknown function: {other}"))),
    }
}

fn eval_single(
    args: &[Expr],
    schema: &[PropertySchema],
    values: &BTreeMap<String, PropertyValue>,
) -> Result<FormulaValue> {
    let a = args
        .first()
        .ok_or_else(|| NotraError::Formula("Expected 1 argument".into()))?;
    eval_expr(a, schema, values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NumberFormat, PropertyType};

    #[test]
    fn evaluate_arithmetic_and_conditionals() {
        let schema = vec![
            PropertySchema {
                id: "p_pts".into(),
                name: "Points".into(),
                property_type: PropertyType::Number {
                    format: NumberFormat::Plain,
                },
                width: None,
                visible: true,
            },
            PropertySchema {
                id: "p_done".into(),
                name: "Done".into(),
                property_type: PropertyType::Checkbox,
                width: None,
                visible: true,
            },
        ];
        let mut values = BTreeMap::new();
        values.insert("p_pts".into(), PropertyValue::Number(8.0));
        values.insert("p_done".into(), PropertyValue::Checkbox(true));

        let res = evaluate_formula(r#"prop("Points") * 2 + 4"#, &schema, &values).unwrap();
        assert_eq!(res, PropertyValue::Number(20.0));

        let label = evaluate_formula(
            r#"if(prop("Done"), concat("Done (", format(prop("Points")), " pts)"), "Open")"#,
            &schema,
            &values,
        )
        .unwrap();
        assert_eq!(label, PropertyValue::Text("Done (8 pts)".into()));
    }
}
