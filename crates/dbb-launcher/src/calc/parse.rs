//! The calculator's parser (§4.4): recursive descent over the tokens, evaluating as it goes. No tree, no variables, no
//! assignment, no loops: the only things it can do are the arithmetic and the function table below.

use super::lex::Tok;

/// Nesting limit: parentheses, function calls, prefix signs and `^` exponents, counted together.
pub(super) const MAX_DEPTH: u32 = 32;

/// Evaluates a whole token list; `None` for a syntax error, a division by zero or a non-finite step.
pub(super) fn eval(toks: &[Tok]) -> Option<f64> {
    let mut p = Parser { toks, pos: 0 };
    let value = p.expr(0)?;
    (p.pos == toks.len()).then_some(value)
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn eat_op(&mut self, op: char) -> bool {
        let hit = self.peek() == Some(&Tok::Op(op));
        self.pos += usize::from(hit);
        hit
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let hit = matches!(self.peek(), Some(Tok::Word(w)) if w == word);
        self.pos += usize::from(hit);
        hit
    }

    /// `expr := term (('+' | '-') term)*`
    fn expr(&mut self, depth: u32) -> Option<f64> {
        let mut v = self.term(depth)?;
        loop {
            if self.eat_op('+') {
                v = finite(v + self.term(depth)?)?;
            } else if self.eat_op('-') {
                v = finite(v - self.term(depth)?)?;
            } else {
                return Some(v);
            }
        }
    }

    /// `term := unary (('*' | '×' | 'x' | '/' | '÷' | 'mod') unary)*`; `×` and `÷` arrive as `*` and `/`.
    fn term(&mut self, depth: u32) -> Option<f64> {
        let mut v = self.unary(depth)?;
        loop {
            if self.eat_op('*') || self.eat_word("x") {
                v = finite(v * self.unary(depth)?)?;
            } else if self.eat_op('/') {
                let d = self.unary(depth)?;
                if d == 0.0 {
                    return None;
                }
                v = finite(v / d)?;
            } else if self.eat_word("mod") {
                let d = self.unary(depth)?;
                if d == 0.0 {
                    return None;
                }
                v = finite(v % d)?;
            } else {
                return Some(v);
            }
        }
    }

    /// `unary := ('-' | '+') unary | power`
    fn unary(&mut self, depth: u32) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        if self.eat_op('-') {
            Some(-self.unary(depth + 1)?)
        } else if self.eat_op('+') {
            self.unary(depth + 1)
        } else {
            self.power(depth)
        }
    }

    /// `power := postfix ('^' unary)?`, right-associative because the exponent is a `unary`.
    fn power(&mut self, depth: u32) -> Option<f64> {
        let base = self.postfix(depth)?;
        if self.eat_op('^') {
            let exp = self.unary(depth + 1)?;
            finite(base.powf(exp))
        } else {
            Some(base)
        }
    }

    /// `postfix := atom '%'?`
    fn postfix(&mut self, depth: u32) -> Option<f64> {
        let v = self.atom(depth)?;
        Some(if self.eat_op('%') { v / 100.0 } else { v })
    }

    /// `atom := number | const | func '(' expr ')' | '(' expr ')'`
    fn atom(&mut self, depth: u32) -> Option<f64> {
        let tok = self.peek()?.clone();
        self.pos += 1;
        match tok {
            Tok::Num(n) => Some(n),
            Tok::Op('(') => self.group(depth),
            Tok::Word(w) => match w.as_str() {
                "pi" | "π" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                _ => self.call(&w, depth),
            },
            Tok::Op(_) => None,
        }
    }

    /// The inside of `( … )`, after the opening parenthesis.
    fn group(&mut self, depth: u32) -> Option<f64> {
        let v = self.expr(depth + 1)?;
        self.eat_op(')').then_some(v)
    }

    /// A function call, after the name. Every function takes one argument in parentheses.
    fn call(&mut self, name: &str, depth: u32) -> Option<f64> {
        let f: fn(f64) -> f64 = match name {
            "sqrt" => f64::sqrt,
            "abs" => f64::abs,
            "round" => f64::round,
            "floor" => f64::floor,
            "ceil" => f64::ceil,
            "ln" => f64::ln,
            "log" => f64::log10,
            "sin" => f64::sin,
            "cos" => f64::cos,
            "tan" => f64::tan,
            _ => return None,
        };
        if !self.eat_op('(') {
            return None;
        }
        finite(f(self.group(depth)?))
    }
}
