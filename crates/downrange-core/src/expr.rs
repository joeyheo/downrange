//! Arithmetic expressions over channels, for derived channels in a mission file.
//!
//!   thrust = "(pt.chamber - 101325) * 0.00052"
//!   tilt   = "deg(atan2(hypot(imu.ax, imu.ay), imu.az))"
//!   armed  = "if(fc.state >= 2 and batt.v > 6.5, 1, 0)"
//!
//! Operators, loosest first: `or`, `and`, `not`, comparisons (`< <= > >= == !=`), `+ -`, `* /`,
//! unary `-`, `^` (right-associative). Comparisons and logic give 1 or 0. Anything non-zero is true.
//! Functions: abs sqrt exp ln log10 sin cos tan asin acos atan atan2 hypot min max pow clamp deg
//! rad floor ceil round sign if. Constants: pi, e, g0 (9.80665).
//!
//! Functions that remember earlier samples: rate delta prev integral ema mean peak valley rising
//! count. Their memory is explicit (`Slot`), advanced once per sample with that sample's vehicle
//! time, and never reads a clock.
//!
//! An expression is compiled once to a short postfix program and evaluated with no allocation.
//! It has no loops and no side effects, so the same samples in the same order always give the
//! same output. That is what lets replay reproduce derived channels exactly.

/// Longest expression text accepted, and deepest nesting. Mission files are untrusted input.
pub const MAX_LEN: usize = 2000;
const MAX_DEPTH: usize = 48;
const MAX_STACK: usize = 64;

#[derive(Debug, Clone, PartialEq)]
enum Op {
    Num(f64),
    Var(u16),
    Neg,
    Not,
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
    Call(Func),
    /// A function with memory, and which of the expression's slots holds it.
    State(SFunc, u16),
}

/// Functions that remember earlier samples of their argument.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SFunc {
    /// Change per second since the previous sample.
    Rate,
    /// Change since the previous sample.
    Delta,
    /// The previous sample.
    Prev,
    /// Time integral, trapezoid rule, from zero at the first sample.
    Integral,
    /// Exponential moving average. Second argument: time constant in seconds.
    Ema,
    /// Mean of the last n samples. n is written as a number, 1 to 1024.
    Mean(u16),
    /// Largest and smallest value so far.
    Peak,
    Valley,
    /// 1 on the sample where the argument becomes true, else 0.
    Rising,
    /// How many times the argument has become true.
    Count,
    Samples,
}

impl SFunc {
    fn lookup(name: &str) -> Option<(SFunc, usize)> {
        Some(match name {
            "rate" => (SFunc::Rate, 1),
            "delta" => (SFunc::Delta, 1),
            "prev" => (SFunc::Prev, 1),
            "integral" => (SFunc::Integral, 1),
            "ema" => (SFunc::Ema, 2),
            "mean" => (SFunc::Mean(1), 2),
            "peak" => (SFunc::Peak, 1),
            "valley" => (SFunc::Valley, 1),
            "rising" => (SFunc::Rising, 1),
            "count" => (SFunc::Count, 1),
            "samples" => (SFunc::Samples, 1),
            _ => return None,
        })
    }
}

/// Most functions with memory in one expression.
pub const MAX_SLOTS: usize = 16;

/// The memory of one function with memory. Make a set with `Expr::new_state`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slot {
    seen: bool,
    /// Time and value of the previous sample.
    t: f64,
    x: f64,
    /// Running result: the integral, the average, the peak, the count, or the last rate.
    acc: f64,
    buf: Vec<f64>,
    head: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Func {
    Abs,
    Sqrt,
    Exp,
    Ln,
    Log10,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Hypot,
    Min,
    Max,
    Pow,
    Clamp,
    Deg,
    Rad,
    Floor,
    Ceil,
    Round,
    Sign,
    If,
}

impl Func {
    fn lookup(name: &str) -> Option<(Func, usize)> {
        Some(match name {
            "abs" => (Func::Abs, 1),
            "sqrt" => (Func::Sqrt, 1),
            "exp" => (Func::Exp, 1),
            "ln" => (Func::Ln, 1),
            "log10" => (Func::Log10, 1),
            "sin" => (Func::Sin, 1),
            "cos" => (Func::Cos, 1),
            "tan" => (Func::Tan, 1),
            "asin" => (Func::Asin, 1),
            "acos" => (Func::Acos, 1),
            "atan" => (Func::Atan, 1),
            "atan2" => (Func::Atan2, 2),
            "hypot" => (Func::Hypot, 2),
            "min" => (Func::Min, 2),
            "max" => (Func::Max, 2),
            "pow" => (Func::Pow, 2),
            "clamp" => (Func::Clamp, 3),
            "deg" => (Func::Deg, 1),
            "rad" => (Func::Rad, 1),
            "floor" => (Func::Floor, 1),
            "ceil" => (Func::Ceil, 1),
            "round" => (Func::Round, 1),
            "sign" => (Func::Sign, 1),
            "if" => (Func::If, 3),
            _ => return None,
        })
    }
}

/// A compiled expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    ops: Vec<Op>,
    /// Names of the variables used, in slot order.
    pub vars: Vec<String>,
    /// How many functions with memory the expression has.
    slots: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExprError(pub String);

impl std::fmt::Display for ExprError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Sym(&'static str),
}

fn lex(text: &str) -> Result<Vec<Tok>, ExprError> {
    let b = text.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    while j < b.len() && b[j].is_ascii_digit() {
                        j += 1;
                    }
                    i = j;
                }
            }
            let s = &text[start..i];
            out.push(Tok::Num(s.parse().map_err(|_| ExprError(format!("'{s}' is not a number")))?));
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Ident(text[start..i].to_string()));
        } else {
            let two = text.get(i..i + 2).unwrap_or("");
            let sym = match two {
                "<=" => Some("<="),
                ">=" => Some(">="),
                "==" => Some("=="),
                "!=" => Some("!="),
                _ => None,
            };
            if let Some(s) = sym {
                out.push(Tok::Sym(s));
                i += 2;
                continue;
            }
            let s = match c {
                b'+' => "+",
                b'-' => "-",
                b'*' => "*",
                b'/' => "/",
                b'^' => "^",
                b'(' => "(",
                b')' => ")",
                b',' => ",",
                b'<' => "<",
                b'>' => ">",
                _ => {
                    let ch = text[i..].chars().next().unwrap_or('?');
                    return Err(ExprError(format!("unexpected character '{ch}'")));
                }
            };
            out.push(Tok::Sym(s));
            i += 1;
        }
    }
    Ok(out)
}

struct Parser<'a, R: FnMut(&str) -> bool> {
    toks: Vec<Tok>,
    pos: usize,
    ops: Vec<Op>,
    vars: Vec<String>,
    known: &'a mut R,
    depth: usize,
    slots: usize,
}

impl<R: FnMut(&str) -> bool> Parser<'_, R> {
    fn peek_sym(&self, s: &str) -> bool {
        matches!(self.toks.get(self.pos), Some(Tok::Sym(t)) if *t == s)
    }
    fn peek_word(&self, w: &str) -> bool {
        matches!(self.toks.get(self.pos), Some(Tok::Ident(t)) if t == w)
    }
    fn eat_sym(&mut self, s: &str) -> bool {
        let hit = self.peek_sym(s);
        if hit {
            self.pos += 1;
        }
        hit
    }
    fn eat_word(&mut self, w: &str) -> bool {
        let hit = self.peek_word(w);
        if hit {
            self.pos += 1;
        }
        hit
    }
    fn nest(&mut self) -> Result<(), ExprError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ExprError(format!("nested more than {MAX_DEPTH} levels deep")));
        }
        Ok(())
    }

    fn or(&mut self) -> Result<(), ExprError> {
        self.nest()?;
        self.and()?;
        while self.eat_word("or") {
            self.and()?;
            self.ops.push(Op::Or);
        }
        self.depth -= 1;
        Ok(())
    }
    fn and(&mut self) -> Result<(), ExprError> {
        self.not()?;
        while self.eat_word("and") {
            self.not()?;
            self.ops.push(Op::And);
        }
        Ok(())
    }
    fn not(&mut self) -> Result<(), ExprError> {
        if self.eat_word("not") {
            self.nest()?;
            self.not()?;
            self.depth -= 1;
            self.ops.push(Op::Not);
            Ok(())
        } else {
            self.cmp()
        }
    }
    fn cmp(&mut self) -> Result<(), ExprError> {
        self.sum()?;
        for (s, op) in [
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("==", Op::Eq),
            ("!=", Op::Ne),
            ("<", Op::Lt),
            (">", Op::Gt),
        ] {
            if self.eat_sym(s) {
                self.sum()?;
                self.ops.push(op);
                break;
            }
        }
        Ok(())
    }
    fn sum(&mut self) -> Result<(), ExprError> {
        self.product()?;
        loop {
            if self.eat_sym("+") {
                self.product()?;
                self.ops.push(Op::Add);
            } else if self.eat_sym("-") {
                self.product()?;
                self.ops.push(Op::Sub);
            } else {
                return Ok(());
            }
        }
    }
    fn product(&mut self) -> Result<(), ExprError> {
        self.unary()?;
        loop {
            if self.eat_sym("*") {
                self.unary()?;
                self.ops.push(Op::Mul);
            } else if self.eat_sym("/") {
                self.unary()?;
                self.ops.push(Op::Div);
            } else {
                return Ok(());
            }
        }
    }
    fn unary(&mut self) -> Result<(), ExprError> {
        if self.eat_sym("-") {
            self.nest()?;
            self.unary()?;
            self.depth -= 1;
            self.ops.push(Op::Neg);
            Ok(())
        } else if self.eat_sym("+") {
            self.nest()?;
            self.unary()?;
            self.depth -= 1;
            Ok(())
        } else {
            self.power()
        }
    }
    fn power(&mut self) -> Result<(), ExprError> {
        self.atom()?;
        if self.eat_sym("^") {
            self.nest()?;
            self.unary()?;
            self.depth -= 1;
            self.ops.push(Op::Pow);
        }
        Ok(())
    }
    fn atom(&mut self) -> Result<(), ExprError> {
        match self.toks.get(self.pos).cloned() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                self.ops.push(Op::Num(n));
                Ok(())
            }
            Some(Tok::Sym("(")) => {
                self.pos += 1;
                self.or()?;
                if !self.eat_sym(")") {
                    return Err(ExprError("missing ')'".into()));
                }
                Ok(())
            }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                if self.eat_sym("(") {
                    if let Some((sfunc, arity)) = SFunc::lookup(&name) {
                        self.or()?;
                        let mut sfunc = sfunc;
                        if arity == 2 {
                            if !self.eat_sym(",") {
                                return Err(ExprError(format!("{name}() takes 2 arguments")));
                            }
                            if let SFunc::Mean(_) = sfunc {
                                // The window is fixed when the mission loads, so memory is bounded.
                                let n = match self.toks.get(self.pos) {
                                    Some(Tok::Num(n)) if n.fract() == 0.0 && (1.0..=1024.0).contains(n) => *n as u16,
                                    _ => return Err(ExprError("mean(x, n): n must be a whole number from 1 to 1024, written out".into())),
                                };
                                self.pos += 1;
                                sfunc = SFunc::Mean(n);
                            } else {
                                self.or()?;
                            }
                        }
                        if !self.eat_sym(")") {
                            return Err(ExprError(format!("{name}() takes {arity} arguments, then ')'")));
                        }
                        if self.slots >= MAX_SLOTS {
                            return Err(ExprError(format!("more than {MAX_SLOTS} functions with memory in one expression")));
                        }
                        self.ops.push(Op::State(sfunc, self.slots as u16));
                        self.slots += 1;
                        return Ok(());
                    }
                    let Some((func, arity)) = Func::lookup(&name) else {
                        return Err(ExprError(format!("unknown function '{name}'")));
                    };
                    for k in 0..arity {
                        if k > 0 && !self.eat_sym(",") {
                            return Err(ExprError(format!("{name}() takes {arity} arguments")));
                        }
                        self.or()?;
                    }
                    if !self.eat_sym(")") {
                        return Err(ExprError(format!("{name}() takes {arity} arguments, then ')'")));
                    }
                    self.ops.push(Op::Call(func));
                    return Ok(());
                }
                match name.as_str() {
                    "pi" => self.ops.push(Op::Num(std::f64::consts::PI)),
                    "e" => self.ops.push(Op::Num(std::f64::consts::E)),
                    "g0" => self.ops.push(Op::Num(9.80665)),
                    "and" | "or" | "not" => return Err(ExprError(format!("'{name}' is not a value"))),
                    _ => {
                        if !(self.known)(&name) {
                            return Err(ExprError(format!("unknown channel '{name}'")));
                        }
                        let slot = match self.vars.iter().position(|v| *v == name) {
                            Some(i) => i,
                            None => {
                                self.vars.push(name);
                                self.vars.len() - 1
                            }
                        };
                        self.ops.push(Op::Var(slot as u16));
                    }
                }
                Ok(())
            }
            Some(Tok::Sym(s)) => Err(ExprError(format!("unexpected '{s}'"))),
            None => Err(ExprError("the expression ends too early".into())),
        }
    }
}

fn truth(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

/// Advance one function with memory by one sample and return its value.
fn step(f: SFunc, s: &mut Slot, x: f64, t: f64, tau: f64) -> f64 {
    // A sample that is not a number teaches nothing: say so and remember nothing.
    if !x.is_finite() || !t.is_finite() {
        return f64::NAN;
    }
    // Vehicle time went backwards: the vehicle restarted. Start over.
    if s.seen && t < s.t {
        *s = Slot::default();
    }
    let first = !s.seen;
    let dt = t - s.t;
    let out = match f {
        SFunc::Rate => {
            if first {
                s.acc = f64::NAN;
            } else if dt > 0.0 {
                s.acc = (x - s.x) / dt;
            }
            s.acc
        }
        SFunc::Delta => {
            if first {
                f64::NAN
            } else {
                x - s.x
            }
        }
        SFunc::Prev => {
            if first {
                f64::NAN
            } else {
                s.x
            }
        }
        SFunc::Integral => {
            if !first {
                s.acc += 0.5 * (x + s.x) * dt;
            }
            s.acc
        }
        SFunc::Ema => {
            if first || tau.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                s.acc = x;
            } else {
                s.acc += (1.0 - (-dt / tau).exp()) * (x - s.acc);
            }
            s.acc
        }
        SFunc::Mean(n) => {
            let n = n as usize;
            if s.buf.len() < n {
                s.buf.push(x);
            } else {
                s.buf[s.head] = x;
                s.head = (s.head + 1) % n;
            }
            // Summed afresh each time: a running sum would drift, and live and replay must agree to the bit.
            s.buf.iter().sum::<f64>() / s.buf.len() as f64
        }
        SFunc::Peak => {
            s.acc = if first { x } else { s.acc.max(x) };
            s.acc
        }
        SFunc::Valley => {
            s.acc = if first { x } else { s.acc.min(x) };
            s.acc
        }
        SFunc::Rising => flag(!first && truth(x) && !truth(s.x)),
        SFunc::Count => {
            if !first && truth(x) && !truth(s.x) {
                s.acc += 1.0;
            }
            s.acc
        }
        SFunc::Samples => {
            s.acc += 1.0;
            s.acc
        }
    };
    s.seen = true;
    s.t = t;
    s.x = x;
    out
}

fn flag(b: bool) -> f64 {
    if b {
        1.0
    } else {
        0.0
    }
}

impl Expr {
    /// Compile `text`. `known` says whether a name is a channel that may be used.
    pub fn parse(text: &str, mut known: impl FnMut(&str) -> bool) -> Result<Expr, ExprError> {
        if text.len() > MAX_LEN {
            return Err(ExprError(format!("longer than {MAX_LEN} characters")));
        }
        let toks = lex(text)?;
        if toks.is_empty() {
            return Err(ExprError("the expression is empty".into()));
        }
        let mut p = Parser {
            toks,
            pos: 0,
            ops: Vec::new(),
            vars: Vec::new(),
            known: &mut known,
            depth: 0,
            slots: 0,
        };
        p.or()?;
        if p.pos != p.toks.len() {
            return Err(ExprError(match &p.toks[p.pos] {
                Tok::Sym(s) => format!("unexpected '{s}'"),
                Tok::Ident(s) => format!("unexpected '{s}'"),
                Tok::Num(n) => format!("unexpected number {n}"),
            }));
        }
        let e = Expr {
            ops: p.ops,
            vars: p.vars,
            slots: p.slots,
        };
        // Check the stack never exceeds the fixed evaluation stack.
        let mut depth = 0usize;
        for op in &e.ops {
            match op {
                Op::Num(_) | Op::Var(_) => depth += 1,
                Op::Neg | Op::Not => {}
                Op::State(SFunc::Ema, _) => depth -= 1,
                Op::State(..) => {}
                Op::Call(f) => depth -= Self::arity(*f) - 1,
                _ => depth -= 1,
            }
            if depth > MAX_STACK {
                return Err(ExprError("the expression is too complex".into()));
            }
        }
        Ok(e)
    }

    fn arity(f: Func) -> usize {
        match f {
            Func::Atan2 | Func::Hypot | Func::Min | Func::Max | Func::Pow => 2,
            Func::Clamp | Func::If => 3,
            _ => 1,
        }
    }

    /// True if the expression uses a function with memory.
    pub fn stateful(&self) -> bool {
        self.slots > 0
    }

    /// Fresh memory for `eval_at`. Empty for an expression without memory.
    pub fn new_state(&self) -> Vec<Slot> {
        vec![Slot::default(); self.slots]
    }

    /// Evaluate with one value per variable, in the order of `self.vars`.
    /// Functions with memory start fresh on every call: use `eval_at` for those.
    pub fn eval(&self, vars: &[f64]) -> f64 {
        if self.slots == 0 {
            self.eval_at(vars, 0.0, &mut [])
        } else {
            self.eval_at(vars, 0.0, &mut self.new_state())
        }
    }

    /// Evaluate one sample taken at vehicle time `t_s` seconds, advancing `state`.
    /// `state` must come from this expression's `new_state`.
    pub fn eval_at(&self, vars: &[f64], t_s: f64, state: &mut [Slot]) -> f64 {
        let mut st = [0.0f64; MAX_STACK];
        let mut n = 0usize;
        for op in &self.ops {
            match op {
                Op::State(f, slot) => {
                    let Some(s) = state.get_mut(*slot as usize) else {
                        return f64::NAN;
                    };
                    let tau = if *f == SFunc::Ema {
                        n -= 1;
                        st[n]
                    } else {
                        0.0
                    };
                    st[n - 1] = step(*f, s, st[n - 1], t_s, tau);
                }
                Op::Num(v) => {
                    st[n] = *v;
                    n += 1;
                }
                Op::Var(i) => {
                    st[n] = vars.get(*i as usize).copied().unwrap_or(f64::NAN);
                    n += 1;
                }
                Op::Neg => st[n - 1] = -st[n - 1],
                Op::Not => st[n - 1] = flag(!truth(st[n - 1])),
                Op::Call(f) => {
                    let k = Self::arity(*f);
                    let a = &st[n - k..n];
                    let r = match f {
                        Func::Abs => a[0].abs(),
                        Func::Sqrt => a[0].sqrt(),
                        Func::Exp => a[0].exp(),
                        Func::Ln => a[0].ln(),
                        Func::Log10 => a[0].log10(),
                        Func::Sin => a[0].sin(),
                        Func::Cos => a[0].cos(),
                        Func::Tan => a[0].tan(),
                        Func::Asin => a[0].asin(),
                        Func::Acos => a[0].acos(),
                        Func::Atan => a[0].atan(),
                        Func::Atan2 => a[0].atan2(a[1]),
                        Func::Hypot => a[0].hypot(a[1]),
                        Func::Min => a[0].min(a[1]),
                        Func::Max => a[0].max(a[1]),
                        Func::Pow => a[0].powf(a[1]),
                        Func::Clamp => {
                            if a[1] <= a[2] {
                                a[0].clamp(a[1], a[2])
                            } else {
                                f64::NAN
                            }
                        }
                        Func::Deg => a[0].to_degrees(),
                        Func::Rad => a[0].to_radians(),
                        Func::Floor => a[0].floor(),
                        Func::Ceil => a[0].ceil(),
                        Func::Round => a[0].round(),
                        Func::Sign => {
                            if a[0] > 0.0 {
                                1.0
                            } else if a[0] < 0.0 {
                                -1.0
                            } else {
                                0.0
                            }
                        }
                        Func::If => {
                            if truth(a[0]) {
                                a[1]
                            } else {
                                a[2]
                            }
                        }
                    };
                    n -= k;
                    st[n] = r;
                    n += 1;
                }
                bin => {
                    let (a, b) = (st[n - 2], st[n - 1]);
                    n -= 2;
                    st[n] = match bin {
                        Op::Add => a + b,
                        Op::Sub => a - b,
                        Op::Mul => a * b,
                        Op::Div => a / b,
                        Op::Pow => a.powf(b),
                        Op::Lt => flag(a < b),
                        Op::Le => flag(a <= b),
                        Op::Gt => flag(a > b),
                        Op::Ge => flag(a >= b),
                        Op::Eq => flag(a == b),
                        Op::Ne => flag(a != b),
                        Op::And => flag(truth(a) && truth(b)),
                        Op::Or => flag(truth(a) || truth(b)),
                        _ => unreachable!("every other op is handled above"),
                    };
                    n += 1;
                }
            }
        }
        st[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(text: &str, names: &[&str], vals: &[f64]) -> f64 {
        let e = Expr::parse(text, |n| names.contains(&n)).unwrap_or_else(|e| panic!("{text}: {e}"));
        let ordered: Vec<f64> = e.vars.iter().map(|v| vals[names.iter().position(|n| n == v).unwrap()]).collect();
        e.eval(&ordered)
    }

    #[test]
    fn arithmetic_precedence_and_associativity() {
        assert_eq!(ev("1 + 2 * 3", &[], &[]), 7.0);
        assert_eq!(ev("(1 + 2) * 3", &[], &[]), 9.0);
        assert_eq!(ev("2 ^ 3 ^ 2", &[], &[]), 512.0);
        assert_eq!(ev("-2 ^ 2", &[], &[]), -4.0);
        assert_eq!(ev("2 ^ -1", &[], &[]), 0.5);
        assert_eq!(ev("10 - 4 - 3", &[], &[]), 3.0);
        assert_eq!(ev("8 / 4 / 2", &[], &[]), 1.0);
        assert_eq!(ev("1.5e3 + .5", &[], &[]), 1500.5);
        assert_eq!(ev("--3", &[], &[]), 3.0);
    }

    #[test]
    fn channels_functions_and_constants() {
        let names = ["pt.chamber", "imu.ax", "imu.ay", "imu.az"];
        let vals = [2_101_325.0, 3.0, 4.0, 5.0];
        assert_eq!(ev("(pt.chamber - 101325) * 0.0005", &names, &vals), 1000.0);
        assert_eq!(ev("hypot(imu.ax, imu.ay)", &names, &vals), 5.0);
        assert!((ev("deg(atan2(hypot(imu.ax, imu.ay), imu.az))", &names, &vals) - 45.0).abs() < 1e-12);
        assert_eq!(ev("clamp(imu.az, 0, 4.5)", &names, &vals), 4.5);
        assert!((ev("imu.az / g0", &names, &vals) - 5.0 / 9.80665).abs() < 1e-15);
        assert_eq!(ev("max(imu.ax, imu.ay) + min(1, 2) + abs(-1) + sign(-9)", &names, &vals), 5.0);
    }

    #[test]
    fn comparisons_and_logic_give_one_or_zero() {
        let names = ["fc.state", "batt.v"];
        assert_eq!(ev("if(fc.state >= 2 and batt.v > 6.5, 1, 0)", &names, &[2.0, 7.0]), 1.0);
        assert_eq!(ev("if(fc.state >= 2 and batt.v > 6.5, 1, 0)", &names, &[2.0, 6.0]), 0.0);
        assert_eq!(ev("not (fc.state == 3) or batt.v < 1", &names, &[3.0, 7.0]), 0.0);
        assert_eq!(ev("fc.state != 3", &names, &[1.0, 0.0]), 1.0);
        assert_eq!(ev("1 < 2 and 2 <= 2 and 3 > 2 and 3 >= 3", &[], &[]), 1.0);
    }

    #[test]
    fn bad_input_gives_nan_or_infinity_never_a_panic() {
        assert!(ev("sqrt(-1)", &[], &[]).is_nan());
        assert!(ev("1 / 0", &[], &[]).is_infinite());
        assert!(ev("clamp(1, 5, 2)", &[], &[]).is_nan());
        assert!(ev("x + 1", &["x"], &[f64::NAN]).is_nan());
        assert_eq!(ev("if(x, 1, 2)", &["x"], &[f64::NAN]), 2.0, "NaN is not true");
    }

    #[test]
    fn errors_say_what_is_wrong() {
        let err = |t: &str| Expr::parse(t, |n| n == "a.b").unwrap_err().0;
        assert!(err("a.b +").contains("ends too early"));
        assert!(err("nope.x * 2").contains("unknown channel 'nope.x'"));
        assert!(err("frob(1)").contains("unknown function 'frob'"));
        assert!(err("atan2(1)").contains("takes 2 arguments"));
        assert!(err("(1 + 2").contains("missing ')'"));
        assert!(err("1 2").contains("unexpected number"));
        assert!(err("1 $ 2").contains("unexpected character '$'"));
        assert!(err("").contains("empty"));
        assert!(err(&"(".repeat(200)).contains("levels deep"));
        assert!(err(&"-".repeat(500)).contains("levels deep"));
        assert!(err(&format!("{}1", "1+".repeat(2000))).contains("longer than"));
    }

    #[test]
    fn a_variable_used_twice_takes_one_slot() {
        let e = Expr::parse("x * x + y", |_| true).unwrap();
        assert_eq!(e.vars, vec!["x".to_string(), "y".to_string()]);
        assert_eq!(e.eval(&[3.0, 1.0]), 10.0);
    }

    #[test]
    fn deep_right_nesting_stays_inside_the_evaluation_stack() {
        // 1+(1+(1+...)) pushes one operand per level before any operator runs.
        let deep = format!("{}1{}", "1+(".repeat(40), ")".repeat(40));
        assert_eq!(Expr::parse(&deep, |_| false).unwrap().eval(&[]), 41.0);
        // Past the nesting limit it is an error, never a stack overrun.
        let too_deep = format!("{}1{}", "1+(".repeat(60), ")".repeat(60));
        assert!(Expr::parse(&too_deep, |_| false).unwrap_err().0.contains("levels deep"));
    }

    fn run(text: &str, samples: &[(f64, f64)]) -> Vec<f64> {
        let e = Expr::parse(text, |n| n == "x").unwrap();
        let mut st = e.new_state();
        samples.iter().map(|(t, x)| e.eval_at(&[*x], *t, &mut st)).collect()
    }

    #[test]
    fn functions_with_memory_follow_the_samples() {
        let ramp = [(0.0, 0.0), (0.5, 1.0), (1.0, 3.0), (2.0, 3.0)];
        let r = run("rate(x)", &ramp);
        assert!(r[0].is_nan(), "no rate from one sample");
        assert_eq!(&r[1..], &[2.0, 4.0, 0.0]);
        assert_eq!(&run("delta(x)", &ramp)[1..], &[1.0, 2.0, 0.0]);
        assert_eq!(&run("prev(x)", &ramp)[1..], &[0.0, 1.0, 3.0]);
        // Trapezoids: 0.25, then 1.0, then 3.0.
        assert_eq!(run("integral(x)", &ramp), vec![0.0, 0.25, 1.25, 4.25]);
        assert_eq!(run("peak(x) - valley(x)", &ramp), vec![0.0, 1.0, 3.0, 3.0]);
        assert_eq!(run("mean(x, 2)", &ramp), vec![0.0, 0.5, 2.0, 3.0]);
        // A step from 0 to 1 seen through a 1 s filter reaches 1 - 1/e after 1 s.
        let e = run("ema(x, 1)", &[(0.0, 0.0), (1.0, 1.0)]);
        assert!((e[1] - (1.0 - (-1.0f64).exp())).abs() < 1e-12);
        let edges = [(0.0, 5.0), (1.0, 0.0), (2.0, 2.0), (3.0, 2.0), (4.0, 0.0), (5.0, 9.0)];
        assert_eq!(run("rising(x > 1)", &edges), vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
        assert_eq!(run("count(x > 1)", &edges), vec![0.0, 0.0, 1.0, 1.0, 1.0, 2.0]);
        assert_eq!(run("samples(x)", &edges), vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        // Two in one expression keep separate memory.
        assert_eq!(run("integral(x) + integral(2 * x)", &ramp)[3], 4.25 * 3.0);
    }

    #[test]
    fn memory_survives_bad_samples_and_restarts_when_time_goes_back() {
        // A NaN sample gives NaN and is not remembered: the next rate spans it.
        let r = run("rate(x)", &[(0.0, 0.0), (1.0, f64::NAN), (2.0, 4.0)]);
        assert!(r[1].is_nan());
        assert_eq!(r[2], 2.0);
        // Two samples at the same time: no division by zero, the last rate stands.
        assert_eq!(run("rate(x)", &[(0.0, 0.0), (1.0, 1.0), (1.0, 5.0)])[2], 1.0);
        // The vehicle reboots and its clock starts again: the integral starts again too.
        assert_eq!(
            run("integral(x)", &[(10.0, 2.0), (11.0, 2.0), (0.0, 2.0), (1.0, 2.0)]),
            vec![0.0, 2.0, 0.0, 2.0]
        );
        // Without memory handed in, eval still answers and never panics.
        let e = Expr::parse("integral(x) + ema(x, 0)", |_| true).unwrap();
        assert!(e.stateful());
        assert_eq!(e.eval(&[3.0]), 3.0);
        assert!(e.eval_at(&[3.0], 0.0, &mut []).is_nan());
    }

    #[test]
    fn memory_is_bounded_when_the_mission_loads() {
        for bad in [
            "mean(x, 0)",
            "mean(x, 2000)",
            "mean(x, 2.5)",
            "mean(x, x)",
            "ema(x)",
            "rate()",
            "rate(x, 1)",
        ] {
            assert!(Expr::parse(bad, |_| true).is_err(), "{bad}");
        }
        let many = (0..MAX_SLOTS + 1).map(|_| "rate(x)").collect::<Vec<_>>().join(" + ");
        assert!(Expr::parse(&many, |_| true).unwrap_err().0.contains("functions with memory"));
        assert!(!Expr::parse("x + 1", |_| true).unwrap().stateful());
    }
}
