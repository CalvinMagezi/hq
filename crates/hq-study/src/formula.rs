//! The sums a study writes: numbers, names, `+ - * /`, brackets and `ceil floor round min max`.
//! A name with no value makes the whole sum unknown, and says which names were missing.

use std::collections::BTreeSet;

use crate::StudyError;

const MAX_LEN: usize = 200;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Mark(char),
}

fn tokens(text: &str) -> Result<Vec<Token>, StudyError> {
    let bad = |what: &str| StudyError::invalid(format!("`{text}`: {what}"));
    if text.len() > MAX_LEN {
        return Err(bad("the sum is too long"));
    }
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c.is_ascii_digit() {
            let mut s = String::new();
            while let Some(&c) = chars.peek().filter(|c| c.is_ascii_digit() || **c == '.') {
                s.push(c);
                chars.next();
            }
            out.push(Token::Number(s.parse().map_err(|_| bad("bad number"))?));
        } else if c.is_ascii_lowercase() {
            let mut s = String::new();
            while let Some(&c) = chars.peek().filter(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || **c == '_' || **c == '.'
            }) {
                s.push(c);
                chars.next();
            }
            out.push(Token::Name(s));
        } else if "+-*/(),".contains(c) {
            out.push(Token::Mark(c));
            chars.next();
        } else {
            return Err(bad(
                "use numbers, names, + - * / ( ) and ceil floor round min max",
            ));
        }
    }
    Ok(out)
}

/// A result, or the names that stopped it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Known(f64),
    Missing(BTreeSet<String>),
}

impl Value {
    fn join(self, other: Value, op: impl Fn(f64, f64) -> f64) -> Value {
        match (self, other) {
            (Value::Known(a), Value::Known(b)) => Value::Known(op(a, b)),
            (Value::Missing(mut a), Value::Missing(b)) => {
                a.extend(b);
                Value::Missing(a)
            }
            (Value::Missing(a), _) | (_, Value::Missing(a)) => Value::Missing(a),
        }
    }

    fn map(self, op: impl Fn(f64) -> f64) -> Value {
        match self {
            Value::Known(a) => Value::Known(op(a)),
            missing => missing,
        }
    }
}

struct Parser<'a, F> {
    text: &'a str,
    tokens: Vec<Token>,
    at: usize,
    lookup: F,
}

impl<F: Fn(&str) -> Value> Parser<'_, F> {
    fn bad(&self) -> StudyError {
        StudyError::invalid(format!("`{}` is not a sum that reads", self.text))
    }

    fn eat(&mut self, mark: char) -> bool {
        if self.tokens.get(self.at) == Some(&Token::Mark(mark)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Result<Value, StudyError> {
        let mut left = self.product()?;
        loop {
            if self.eat('+') {
                left = left.join(self.product()?, |a, b| a + b);
            } else if self.eat('-') {
                left = left.join(self.product()?, |a, b| a - b);
            } else {
                return Ok(left);
            }
        }
    }

    fn product(&mut self) -> Result<Value, StudyError> {
        let mut left = self.term()?;
        loop {
            if self.eat('*') {
                left = left.join(self.term()?, |a, b| a * b);
            } else if self.eat('/') {
                let right = self.term()?;
                if right == Value::Known(0.0) {
                    return Err(StudyError::invalid(format!(
                        "`{}` divides by zero",
                        self.text
                    )));
                }
                left = left.join(right, |a, b| a / b);
            } else {
                return Ok(left);
            }
        }
    }

    fn term(&mut self) -> Result<Value, StudyError> {
        if self.eat('-') {
            return Ok(self.term()?.map(|a| -a));
        }
        if self.eat('(') {
            let inner = self.sum()?;
            return if self.eat(')') {
                Ok(inner)
            } else {
                Err(self.bad())
            };
        }
        let token = self
            .tokens
            .get(self.at)
            .cloned()
            .ok_or_else(|| self.bad())?;
        self.at += 1;
        match token {
            Token::Number(n) => Ok(Value::Known(n)),
            Token::Name(name) if self.eat('(') => self.call(&name),
            Token::Name(name) => Ok((self.lookup)(&name)),
            Token::Mark(_) => Err(self.bad()),
        }
    }

    fn call(&mut self, name: &str) -> Result<Value, StudyError> {
        let mut args = vec![self.sum()?];
        while self.eat(',') {
            args.push(self.sum()?);
        }
        if !self.eat(')') {
            return Err(self.bad());
        }
        let mut args = args.into_iter();
        let first = args.next().ok_or_else(|| self.bad())?;
        match name {
            // A hair is taken off first, so that 16.000000000001 posts is 16 and not 17.
            "ceil" if args.len() == 0 => Ok(first.map(|a| (a - 1e-9).ceil())),
            "floor" if args.len() == 0 => Ok(first.map(|a| (a + 1e-9).floor())),
            "round" if args.len() == 0 => Ok(first.map(f64::round)),
            "min" => Ok(args.fold(first, |a, b| a.join(b, f64::min))),
            "max" => Ok(args.fold(first, |a, b| a.join(b, f64::max))),
            _ => Err(self.bad()),
        }
    }
}

/// Works `text` out, asking `lookup` for each name.
pub(crate) fn eval(text: &str, lookup: impl Fn(&str) -> Value) -> Result<Value, StudyError> {
    let mut parser = Parser {
        text,
        tokens: tokens(text)?,
        at: 0,
        lookup,
    };
    let value = parser.sum()?;
    if parser.at != parser.tokens.len() {
        return Err(parser.bad());
    }
    if let Value::Known(v) = value
        && !v.is_finite()
    {
        return Err(parser.bad());
    }
    Ok(value)
}

/// The names a sum uses, functions left out. Fails when the sum does not read.
pub(crate) fn names(text: &str) -> Result<BTreeSet<String>, StudyError> {
    let all = tokens(text)?;
    // A stand-in of 1 for every name shows whether the shape is sound.
    eval(text, |_| Value::Known(1.0))?;
    Ok(all
        .iter()
        .enumerate()
        .filter_map(|(i, t)| match t {
            Token::Name(n) if all.get(i + 1) != Some(&Token::Mark('(')) => Some(n.clone()),
            _ => None,
        })
        .collect())
}

/// A number as a person writes it: no trailing zeros, at most three places.
pub(crate) fn written(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}
