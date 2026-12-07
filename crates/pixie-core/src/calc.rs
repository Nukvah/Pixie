//! A small calculator for the `=` prefix.
//!
//! Supports `+ - * / ^`, parentheses, unary minus, decimal commas or points,
//! and percentages: `200 + 15%` adds 15 percent of 200, while `15% * 200`
//! or a lone `15%` reads the percentage as 0.15.

#[derive(Debug, PartialEq)]
pub enum CalcError {
    Empty,
    Syntax,
    DivideByZero,
}

/// Evaluates an expression and returns the result.
pub fn eval(input: &str) -> Result<f64, CalcError> {
    let chars: Vec<char> = input.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.is_empty() {
        return Err(CalcError::Empty);
    }
    let mut p = Parser { s: chars, i: 0 };
    let v = p.expr()?.value();
    if p.i != p.s.len() {
        return Err(CalcError::Syntax);
    }
    if v.is_finite() {
        Ok(v)
    } else {
        Err(CalcError::Syntax)
    }
}

/// Formats a result for display: no trailing zeros, at most 10 decimals.
pub fn format(v: f64) -> String {
    let rounded = (v * 1e10).round() / 1e10;
    let mut s = format!("{rounded:.10}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

#[derive(Clone, Copy)]
struct Val {
    v: f64,
    /// Set when the operand was written as `N%` and nothing has used it yet.
    pct: bool,
}

impl Val {
    fn plain(v: f64) -> Val {
        Val { v, pct: false }
    }
    fn value(self) -> f64 {
        if self.pct {
            self.v / 100.0
        } else {
            self.v
        }
    }
}

struct Parser {
    s: Vec<char>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Result<Val, CalcError> {
        let mut left = self.term()?;
        loop {
            let sign = if self.eat('+') {
                1.0
            } else if self.eat('-') {
                -1.0
            } else {
                return Ok(left);
            };
            let right = self.term()?;
            let base = left.value();
            // `a + b%` means a plus b percent of a.
            let delta = if right.pct {
                base * right.v / 100.0
            } else {
                right.v
            };
            left = Val::plain(base + sign * delta);
        }
    }

    fn term(&mut self) -> Result<Val, CalcError> {
        let mut left = self.unary()?;
        loop {
            if self.eat('*') || self.eat('×') {
                let r = self.unary()?;
                left = Val::plain(left.value() * r.value());
            } else if self.eat('/') || self.eat('÷') {
                let r = self.unary()?.value();
                if r == 0.0 {
                    return Err(CalcError::DivideByZero);
                }
                left = Val::plain(left.value() / r);
            } else {
                return Ok(left);
            }
        }
    }

    fn unary(&mut self) -> Result<Val, CalcError> {
        if self.eat('-') {
            let v = self.unary()?;
            return Ok(Val {
                v: -v.v,
                pct: v.pct,
            });
        }
        if self.eat('+') {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Result<Val, CalcError> {
        let base = self.atom()?;
        if self.eat('^') {
            let exp = self.unary()?.value();
            return Ok(Val::plain(base.value().powf(exp)));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Val, CalcError> {
        let mut v = if self.eat('(') {
            let inner = self.expr()?.value();
            if !self.eat(')') {
                return Err(CalcError::Syntax);
            }
            inner
        } else {
            self.number()?
        };
        let pct = self.eat('%');
        if pct && self.peek().is_some_and(|c| c.is_ascii_digit()) {
            return Err(CalcError::Syntax);
        }
        if !pct && self.peek() == Some('(') {
            // `2(3+4)` reads as multiplication.
            self.i += 1;
            let inner = self.expr()?.value();
            if !self.eat(')') {
                return Err(CalcError::Syntax);
            }
            v *= inner;
        }
        Ok(Val { v, pct })
    }

    fn number(&mut self) -> Result<f64, CalcError> {
        let start = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '.' || c == ',' {
                self.i += 1;
            } else {
                break;
            }
        }
        if start == self.i {
            return Err(CalcError::Syntax);
        }
        let text: String = self.s[start..self.i]
            .iter()
            .map(|&c| if c == ',' { '.' } else { c })
            .collect();
        text.parse().map_err(|_| CalcError::Syntax)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str) -> String {
        format(eval(s).unwrap())
    }

    #[test]
    fn arithmetic() {
        assert_eq!(ev("1 + 2 * 3"), "7");
        assert_eq!(ev("(1 + 2) * 3"), "9");
        assert_eq!(ev("2^10"), "1024");
        assert_eq!(ev("-3 + 5"), "2");
        assert_eq!(ev("7 / 2"), "3.5");
        assert_eq!(ev("0,5 * 4"), "2");
        assert_eq!(ev("2(3+4)"), "14");
        assert_eq!(ev("0.1 + 0.2"), "0.3");
    }

    #[test]
    fn percentages() {
        assert_eq!(ev("128 * 1.2 + 15%"), "176.64");
        assert_eq!(ev("200 - 10%"), "180");
        assert_eq!(ev("15% * 200"), "30");
        assert_eq!(ev("50%"), "0.5");
    }

    #[test]
    fn errors() {
        assert_eq!(eval(""), Err(CalcError::Empty));
        assert_eq!(eval("1 +"), Err(CalcError::Syntax));
        assert_eq!(eval("(1"), Err(CalcError::Syntax));
        assert_eq!(eval("1 / 0"), Err(CalcError::DivideByZero));
        assert_eq!(eval("starfall"), Err(CalcError::Syntax));
    }
}
