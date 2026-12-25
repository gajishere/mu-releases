//! The chat calculator: an expression evaluator served as a one-tool MCP server over stdio
//! (`mu --calc-mcp`). It parses numbers, operators and a fixed list of functions, and nothing
//! else: no variables, no files, no network, so a chat can use it without being able to run code.
//! Whole numbers and fractions stay exact; roots, logs and trigonometry fall back to `f64` and
//! say so.

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

/// Command-line flag that turns the mu executable into the calculator server.
pub const SERVE_FLAG: &str = "--calc-mcp";
/// MCP server name; Claude shows the tool as `mcp__mu_calc__calculate`.
pub const MCP_NAME: &str = "mu_calc";

const MAX_INPUT: usize = 2_000;
const MAX_DEPTH: usize = 64;
/// Ceiling on any exact value (about 10,000 digits), so `9^9^9` is refused, not computed.
const MAX_BITS: u64 = 35_000;
/// Many steps on values near that ceiling add up, so the whole expression has a limit too.
const MAX_TIME: Duration = Duration::from_secs(2);
const MAX_FACTORIAL: u64 = 3_000;

#[derive(Clone, Debug)]
enum Num {
    Exact(BigRational),
    Approx(f64),
}

impl Num {
    fn int(n: i64) -> Num {
        Num::Exact(BigRational::from_integer(n.into()))
    }

    fn to_f64(&self) -> Result<f64, String> {
        match self {
            Num::Exact(r) => r.to_f64().filter(|f| f.is_finite()).ok_or_else(|| "value too large".into()),
            Num::Approx(f) => Ok(*f),
        }
    }

    fn approx(f: f64) -> Result<Num, String> {
        if f.is_finite() {
            Ok(Num::Approx(f))
        } else {
            Err("result is not a finite real number".into())
        }
    }

    /// A whole, exact value; the integer functions refuse anything else.
    fn whole(&self, what: &str) -> Result<BigInt, String> {
        match self {
            Num::Exact(r) if r.is_integer() => Ok(r.to_integer()),
            _ => Err(format!("{what} needs exact whole numbers")),
        }
    }
}

fn bits(r: &BigRational) -> u64 {
    r.numer().bits().max(r.denom().bits())
}

fn checked(r: BigRational) -> Result<Num, String> {
    if bits(&r) > MAX_BITS {
        Err("result is too large to compute exactly".into())
    } else {
        Ok(Num::Exact(r))
    }
}

fn binary(op: char, a: Num, b: Num) -> Result<Num, String> {
    if let (Num::Exact(x), Num::Exact(y)) = (&a, &b) {
        match op {
            '+' => return checked(x + y),
            '-' => return checked(x - y),
            '*' => return checked(x * y),
            '/' => {
                if y.is_zero() {
                    return Err("division by zero".into());
                }
                return checked(x / y);
            }
            '%' => {
                if y.is_zero() {
                    return Err("division by zero".into());
                }
                // Mathematical mod: the result takes the divisor's sign.
                return checked(x - y * (x / y).floor());
            }
            '^' => {
                if let Some(n) = y.is_integer().then(|| y.to_integer().to_i64()).flatten() {
                    return power(x, n);
                }
            }
            _ => {}
        }
    }
    let (x, y) = (a.to_f64()?, b.to_f64()?);
    match op {
        '+' => Num::approx(x + y),
        '-' => Num::approx(x - y),
        '*' => Num::approx(x * y),
        '/' if y == 0.0 => Err("division by zero".into()),
        '/' => Num::approx(x / y),
        '%' if y == 0.0 => Err("division by zero".into()),
        '%' => Num::approx(x - y * (x / y).floor()),
        '^' => Num::approx(x.powf(y)),
        _ => Err("unknown operator".into()),
    }
}

fn power(base: &BigRational, exp: i64) -> Result<Num, String> {
    if base.is_zero() && exp < 0 {
        return Err("division by zero".into());
    }
    if base.is_zero() {
        return Ok(Num::int(i64::from(exp == 0)));
    }
    if base.abs().is_one() {
        let negative = base.is_negative() && exp % 2 != 0;
        return Ok(Num::int(if negative { -1 } else { 1 }));
    }
    let n = exp.unsigned_abs();
    let n32 = u32::try_from(n).ok().filter(|_| bits(base).saturating_mul(n) <= MAX_BITS);
    let Some(n32) = n32 else {
        return Err("result is too large to compute exactly".into());
    };
    let r = BigRational::new(base.numer().pow(n32), base.denom().pow(n32));
    checked(if exp < 0 { r.recip() } else { r })
}

fn factorial(n: u64) -> BigInt {
    (2..=n).fold(BigInt::one(), |acc, k| acc * k)
}

fn small(v: &Num, what: &str, max: u64) -> Result<u64, String> {
    v.whole(what)?
        .to_u64()
        .filter(|n| *n <= max)
        .ok_or_else(|| format!("{what} needs a whole number from 0 to {max}"))
}

fn gcd(a: BigInt, b: BigInt) -> BigInt {
    let (mut a, mut b) = (a.abs(), b.abs());
    while !b.is_zero() {
        let r = &a % &b;
        a = std::mem::replace(&mut b, r);
    }
    a
}

fn call(name: &str, args: &[Num]) -> Result<Num, String> {
    let one = || match args {
        [a] => Ok(a),
        _ => Err(format!("{name} takes one argument")),
    };
    let two = || match args {
        [a, b] => Ok((a, b)),
        _ => Err(format!("{name} takes two arguments")),
    };
    let float = |f: fn(f64) -> f64| Num::approx(f(one()?.to_f64()?));
    let int = |r: BigInt| checked(BigRational::from_integer(r));
    match name {
        "sqrt" => {
            let a = one()?;
            // Perfect squares stay exact.
            if let Num::Exact(r) = a {
                if !r.is_negative() {
                    let (n, d) = (r.numer().sqrt(), r.denom().sqrt());
                    if &n * &n == *r.numer() && &d * &d == *r.denom() {
                        return checked(BigRational::new(n, d));
                    }
                }
            }
            Num::approx(a.to_f64()?.sqrt())
        }
        "cbrt" => float(f64::cbrt),
        "exp" => float(f64::exp),
        "ln" => float(f64::ln),
        "log2" => float(f64::log2),
        "log10" => float(f64::log10),
        "log" => match args {
            [a] => Num::approx(a.to_f64()?.log10()),
            [a, base] => Num::approx(a.to_f64()?.log(base.to_f64()?)),
            _ => Err("log takes one or two arguments".into()),
        },
        "sin" => float(f64::sin),
        "cos" => float(f64::cos),
        "tan" => float(f64::tan),
        "asin" => float(f64::asin),
        "acos" => float(f64::acos),
        "atan" => float(f64::atan),
        "atan2" => {
            let (y, x) = two()?;
            Num::approx(y.to_f64()?.atan2(x.to_f64()?))
        }
        "abs" => match one()? {
            Num::Exact(r) => Ok(Num::Exact(r.abs())),
            Num::Approx(f) => Num::approx(f.abs()),
        },
        "floor" | "ceil" | "round" => match one()? {
            Num::Exact(r) => Ok(Num::Exact(match name {
                "floor" => r.floor(),
                "ceil" => r.ceil(),
                _ => r.round(),
            })),
            Num::Approx(f) => Num::approx(match name {
                "floor" => f.floor(),
                "ceil" => f.ceil(),
                _ => f.round(),
            }),
        },
        "min" | "max" => {
            let mut best = args.first().ok_or_else(|| format!("{name} needs arguments"))?;
            for a in &args[1..] {
                let less = match (a, best) {
                    (Num::Exact(x), Num::Exact(y)) => x < y,
                    _ => a.to_f64()? < best.to_f64()?,
                };
                if less == (name == "min") {
                    best = a;
                }
            }
            Ok(best.clone())
        }
        "mod" => {
            let (a, b) = two()?;
            binary('%', a.clone(), b.clone())
        }
        "gcd" | "lcm" => {
            let (a, b) = two()?;
            let (a, b) = (a.whole(name)?, b.whole(name)?);
            let g = gcd(a.clone(), b.clone());
            if name == "gcd" {
                int(g)
            } else if g.is_zero() {
                int(BigInt::zero())
            } else {
                int((a / g * b).abs())
            }
        }
        "factorial" => int(factorial(small(one()?, "factorial", MAX_FACTORIAL)?)),
        "ncr" | "npr" => {
            let (n, k) = two()?;
            let n = small(n, name, 100_000)?;
            let k = small(k, name, 100_000)?;
            if k > n {
                return Ok(Num::int(0));
            }
            let steps = if name == "ncr" { k.min(n - k) } else { k };
            if steps > MAX_FACTORIAL {
                return Err("result is too large to compute exactly".into());
            }
            let mut acc = BigInt::one();
            for i in 0..steps {
                acc *= n - i;
                if name == "ncr" {
                    acc /= i + 1;
                }
            }
            int(acc)
        }
        _ => Err(format!("unknown function `{name}`")),
    }
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    depth: usize,
    deadline: Instant,
}

impl Parser<'_> {
    fn in_time(&self) -> Result<(), String> {
        if Instant::now() > self.deadline { Err("this takes too long to compute".into()) } else { Ok(()) }
    }

    fn peek(&mut self) -> Option<u8> {
        while self.src.get(self.pos).is_some_and(u8::is_ascii_whitespace) {
            self.pos += 1;
        }
        self.src.get(self.pos).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == Some(c);
        self.pos += usize::from(hit);
        hit
    }

    fn expr(&mut self) -> Result<Num, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("expression is nested too deeply".into());
        }
        let mut v = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.pos += 1;
            self.in_time()?;
            v = binary(op as char, v, self.term()?)?;
        }
        self.depth -= 1;
        Ok(v)
    }

    fn term(&mut self) -> Result<Num, String> {
        let mut v = self.unary()?;
        while let Some(op @ (b'*' | b'/' | b'%')) = self.peek() {
            self.pos += 1;
            self.in_time()?;
            v = binary(op as char, v, self.unary()?)?;
        }
        Ok(v)
    }

    /// Minus binds looser than `^`, so `-2^2` is `-4`.
    fn unary(&mut self) -> Result<Num, String> {
        let mut negate = false;
        loop {
            if self.eat(b'-') {
                negate = !negate;
            } else if !self.eat(b'+') {
                break;
            }
        }
        let v = self.pow()?;
        if negate { binary('-', Num::int(0), v) } else { Ok(v) }
    }

    fn pow(&mut self) -> Result<Num, String> {
        let base = self.postfix()?;
        if !self.eat(b'^') {
            return Ok(base);
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("expression is nested too deeply".into());
        }
        let exp = self.unary()?; // right associative
        self.depth -= 1;
        self.in_time()?;
        binary('^', base, exp)
    }

    fn postfix(&mut self) -> Result<Num, String> {
        let mut v = self.atom()?;
        while self.eat(b'!') {
            self.in_time()?;
            v = call("factorial", &[v])?;
        }
        Ok(v)
    }

    fn atom(&mut self) -> Result<Num, String> {
        match self.peek() {
            Some(b'(') => {
                self.pos += 1;
                let v = self.expr()?;
                if !self.eat(b')') {
                    return Err("missing `)`".into());
                }
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => self.number(),
            Some(c) if c.is_ascii_alphabetic() => {
                let start = self.pos;
                while self.src.get(self.pos).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                    self.pos += 1;
                }
                let name = String::from_utf8_lossy(&self.src[start..self.pos]).to_ascii_lowercase();
                if !self.eat(b'(') {
                    return match name.as_str() {
                        "pi" => Ok(Num::Approx(std::f64::consts::PI)),
                        "e" => Ok(Num::Approx(std::f64::consts::E)),
                        _ => Err(format!("unknown name `{name}`")),
                    };
                }
                let mut args = Vec::new();
                if !self.eat(b')') {
                    loop {
                        args.push(self.expr()?);
                        if args.len() > 100 {
                            return Err("too many arguments".into());
                        }
                        if !self.eat(b',') {
                            break;
                        }
                    }
                    if !self.eat(b')') {
                        return Err("missing `)`".into());
                    }
                }
                self.in_time()?;
                call(&name, &args)
            }
            Some(c) => Err(format!("unexpected `{}`", c as char)),
            None => Err("expression ends too early".into()),
        }
    }

    /// `12`, `1_000_000`, `.5`, `6.02e23`: read as an exact decimal.
    fn number(&mut self) -> Result<Num, String> {
        let mut digits = String::new();
        let mut scale: i64 = 0;
        let mut seen_point = false;
        while let Some(&c) = self.src.get(self.pos) {
            match c {
                b'0'..=b'9' => {
                    digits.push(c as char);
                    scale -= i64::from(seen_point);
                }
                b'.' if !seen_point => seen_point = true,
                b'_' => {}
                _ => break,
            }
            self.pos += 1;
        }
        if digits.is_empty() {
            return Err("a number needs digits".into());
        }
        // An exponent only when digits follow, so `2*e` still means Euler's number.
        if matches!(self.src.get(self.pos), Some(b'e' | b'E')) {
            let mut at = self.pos + 1;
            let negative = self.src.get(at) == Some(&b'-');
            at += usize::from(matches!(self.src.get(at), Some(b'+' | b'-')));
            let start = at;
            while self.src.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            if at > start {
                let exp: i64 = std::str::from_utf8(&self.src[start..at])
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .filter(|e| *e <= 10_000)
                    .ok_or("exponent is too large")?;
                scale += if negative { -exp } else { exp };
                self.pos = at;
            }
        }
        let n: BigInt = digits.parse().map_err(|_| "bad number")?;
        let shift = BigInt::from(10).pow(u32::try_from(scale.unsigned_abs()).map_err(|_| "bad number")?);
        checked(if scale >= 0 {
            BigRational::from_integer(n * shift)
        } else {
            BigRational::new(n, shift)
        })
    }
}

/// Exact decimal expansion of a fraction to `places` digits, truncated (`…` marks a cut).
fn decimal(r: &BigRational, places: u32) -> String {
    let sign = if r.is_negative() { "-" } else { "" };
    let (n, d) = (r.numer().abs(), r.denom().clone());
    let whole = &n / &d;
    let mut rest = n % &d;
    if rest.is_zero() {
        return format!("{sign}{whole}");
    }
    let mut out = format!("{sign}{whole}.");
    for _ in 0..places {
        rest *= 10;
        out.push_str(&(&rest / &d).to_string());
        rest %= &d;
        if rest.is_zero() {
            return out;
        }
    }
    out.push('…');
    out
}

/// Evaluates one expression into the text the model sees.
pub fn evaluate(expression: &str) -> Result<String, String> {
    if expression.len() > MAX_INPUT {
        return Err("expression is too long".into());
    }
    let mut p = Parser { src: expression.as_bytes(), pos: 0, depth: 0, deadline: Instant::now() + MAX_TIME };
    let v = p.expr()?;
    if p.peek().is_some() {
        return Err(format!("unexpected text at position {}", p.pos + 1));
    }
    Ok(match v {
        Num::Exact(r) if r.is_integer() => r.to_integer().to_string(),
        Num::Exact(r) => format!("{}/{} (decimal {})", r.numer(), r.denom(), decimal(&r, 30)),
        Num::Approx(f) => format!("≈ {f} (floating point, about 15 significant digits)"),
    })
}

/// Reply to one JSON-RPC message, or `None` for notifications and anything unreadable.
fn respond(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let result = match msg.get("method")?.as_str()? {
        "initialize" => json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").cloned().unwrap_or_else(|| "2025-06-18".into()),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": MCP_NAME, "version": env!("CARGO_PKG_VERSION")},
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": [{
            "name": "calculate",
            "description": "Exact calculator. Use it for any arithmetic you would not do reliably in your head. Whole numbers and fractions are exact; roots, logs and trigonometry are floating point. Operators + - * / % ^ !, parentheses, pi, e, and sqrt cbrt abs floor ceil round exp ln log log2 log10 sin cos tan asin acos atan atan2 min max mod gcd lcm factorial ncr npr. Angles are radians.",
            "inputSchema": {
                "type": "object",
                "properties": {"expression": {"type": "string", "description": "e.g. 123456789*987654321 or sqrt(2)/3"}},
                "required": ["expression"],
            },
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        }]}),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(Value::as_str);
            let expr = msg.pointer("/params/arguments/expression").and_then(Value::as_str);
            let (text, is_error) = match (name, expr) {
                (Some("calculate"), Some(e)) => match evaluate(e) {
                    Ok(v) => (v, false),
                    Err(e) => (e, true),
                },
                _ => ("expected calculate with an `expression` string".to_string(), true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": is_error})
        }
        _ => {
            return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}}));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// The server loop: one JSON message per line until stdin closes.
pub fn serve_stdio() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(reply) = respond(&msg) {
            if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(e: &str) -> String {
        evaluate(e).unwrap_or_else(|err| panic!("{e}: {err}"))
    }

    #[test]
    fn long_work_stops() {
        let start = Instant::now();
        let _ = evaluate(&format!("(7/3)^12000{}", "+1".repeat(980)));
        let _ = evaluate(&format!("gcd({}3^22000)", "2^34000+1,".repeat(99)));
        assert!(start.elapsed() < 10 * MAX_TIME, "{:?}", start.elapsed());
    }

    #[test]
    fn exact_arithmetic_and_functions() {
        assert_eq!(ok("123456789 * 987654321"), "121932631112635269");
        assert_eq!(ok("2^100"), "1267650600228229401496703205376");
        assert_eq!(ok("20!"), "2432902008176640000");
        assert_eq!(ok("1/3 + 1/6"), "1/2 (decimal 0.5)");
        assert_eq!(ok("0.1 + 0.2"), "3/10 (decimal 0.3)");
        assert_eq!(ok("-2^2"), "-4");
        assert_eq!(ok("2^-2"), "1/4 (decimal 0.25)");
        assert_eq!(ok("2^3^2"), "512");
        assert_eq!(ok("sqrt(144/49)"), "12/7 (decimal 1.714285714285714285714285714285…)");
        assert_eq!(ok("ncr(52, 5)"), "2598960");
        assert_eq!(ok("gcd(84, 36) + lcm(4, 6)"), "24");
        assert_eq!(ok("-7 % 3"), "2");
        assert_eq!(ok("1_000_000 * 1.5e3"), "1500000000");
        assert_eq!(ok("max(3, 9, 1) - min(3, 9, 1)"), "8");
        assert!(ok("sqrt(2)").starts_with("≈ 1.41421356237"));
        assert!(ok("2*e").starts_with("≈ 5.43656365691"));
    }

    #[test]
    fn refuses_what_it_cannot_do_and_stays_bounded() {
        for bad in [
            "1/0", "9^9^9", "100000!", "x + 1", "system(1)", "2 +", "(1", "1 2", "sqrt(-1)", "ln(0)",
            "1e999999999", "",
        ] {
            assert!(evaluate(bad).is_err(), "{bad}");
        }
        let deep = format!("{}1{}", "(".repeat(5_000), ")".repeat(5_000));
        assert!(evaluate(&deep).is_err());
        assert!(evaluate(&"-".repeat(1_999)).is_err());
        assert!(evaluate(&format!("2{}", "^1".repeat(900))).is_err());
    }

    #[test]
    fn speaks_enough_mcp() {
        let init = respond(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert!(respond(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let call = respond(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"calculate","arguments":{"expression":"6*7"}}})).unwrap();
        assert_eq!(call["result"]["content"][0]["text"], "42");
        assert_eq!(call["result"]["isError"], false);
    }
}
