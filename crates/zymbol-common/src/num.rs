//! The numeric model of Zymbol — one definition, every engine.
//!
//! # Why this file exists
//!
//! Zymbol never declared its integer type, so each engine inherited the one its
//! host offered: `i64` in the two Rust engines, an IEEE-754 double in the
//! browser, and OCaml's 63-bit `int` in `zyml` (retired 2026-08-17, and one of
//! the four answers below). `10 ^ 20` produced four different answers
//! — a runtime error, two different wrapped values, and a float that happened
//! to be exact — and the parity gate never noticed, because the corpus held no
//! program that could overflow.
//!
//! From v0.0.9 to v0.0.12 the type was the *safe integer*, ±(2⁵³ − 1), the range
//! a double holds exactly, so that no engine paid for anything wider. Since
//! v0.0.13 (D-03) it is **±(2⁶³ − 1)**: an identifier of a database, a counter of
//! nanoseconds or a number of a JSON document fits. The two Rust engines hold it
//! in an `i64`; the browser's hold it in a `Number` while it is a safe integer
//! and in a `BigInt` outside, so the small numbers of every program cost what
//! they did.
//!
//! # The rules
//!
//! - An integer is in `[ZY_INT_MIN, ZY_INT_MAX]` = ±(2⁶³ − 1). Anything outside
//!   is not a Zymbol integer, whether it arrives from a literal, an arithmetic
//!   result, a cast, or a database column.
//! - Leaving the range is a **`##Range` error**, never a wrapped value and never
//!   a silent promotion to float. The whole point of a fixed range is that
//!   crossing it is observable.
//! - Floats are IEEE-754 doubles and keep IEEE-754 semantics: overflow yields
//!   `inf`, which is a value, not an error.
//! - An Int above 2⁵³ has no exact Float in general. Arithmetic with a Float
//!   takes the nearest one, as Python does; a **comparison is exact** (D-16),
//!   see [`cmp_int_float`], or `9007199254740993 == 9007199254740992.0` would be
//!   true.
//!
//! The engine that is not Rust reimplements these same rules — see
//! `web/src/zymbol/zymbol.js`. The error messages are spelled identically,
//! because `zyq consensus` compares text. (`zyml/src/value.ml` was the third
//! such reimplementation; that engine was retired on 2026-08-17 and its
//! repository is archived, so nothing here has to stay in step with it.)

use std::cmp::Ordering;

/// The largest Zymbol integer: 2⁶³ − 1.
pub const ZY_INT_MAX: i64 = i64::MAX;

/// The smallest Zymbol integer: −(2⁶³ − 1).
///
/// Deliberately symmetric. An `i64` holds −2⁶³ too, but `-ZY_INT_MAX` keeps
/// negation total: every integer's negation is an integer, so `-x` and `abs(x)`
/// can never raise `##Range`.
pub const ZY_INT_MIN: i64 = -ZY_INT_MAX;

/// The end a program did not write, `$[2..]`: the one `i64` that is not an Int,
/// so no program can write it either.
pub const OPEN_END: i64 = i64::MIN;

/// The range as it is spelled to users. Kept next to the constants so a
/// message can never drift from the bound it is quoting.
pub const ZY_INT_RANGE_HELP: &str = "integers range from -9223372036854775807 to 9223372036854775807 (±(2⁶³−1))";

/// True when `v` is a Zymbol integer.
#[inline(always)]
pub const fn in_int_range(v: i64) -> bool {
    v != i64::MIN
}

/// The result of an integer operation, or `None` if it left the range.
///
/// Takes the `i64` the operation produced without overflowing: there is no
/// headroom over `ZY_INT_MAX`, so every caller goes through the `checked_*`
/// family first, and what is left to refuse here is −2⁶³ alone.
#[inline(always)]
pub const fn checked(v: i64) -> Option<i64> {
    if in_int_range(v) { Some(v) } else { None }
}

/// `a + b`, or `None` if the sum is not a Zymbol integer.
#[inline(always)]
pub const fn add(a: i64, b: i64) -> Option<i64> {
    match a.checked_add(b) {
        Some(v) => checked(v),
        None => None,
    }
}

/// `a - b`, or `None` if the difference is not a Zymbol integer.
#[inline(always)]
pub const fn sub(a: i64, b: i64) -> Option<i64> {
    match a.checked_sub(b) {
        Some(v) => checked(v),
        None => None,
    }
}

/// `a * b`, or `None` if the product is not a Zymbol integer.
#[inline(always)]
pub const fn mul(a: i64, b: i64) -> Option<i64> {
    match a.checked_mul(b) {
        Some(v) => checked(v),
        None => None,
    }
}

/// `-a`. Total on in-range operands, by the symmetry of the bounds.
#[inline(always)]
pub const fn neg(a: i64) -> Option<i64> {
    checked(-a)
}

/// `base ^ exp` for a non-negative `exp`, or `None` if it is not a Zymbol
/// integer. A negative exponent is a float operation and never reaches here.
///
/// Checks every intermediate product rather than only the result: with an
/// `i64` accumulator a partial product could wrap past the range and land back
/// inside it, which is exactly the silent answer this module exists to prevent.
pub fn pow(base: i64, exp: u32) -> Option<i64> {
    // Settle the three bases whose powers never leave the range first. Without
    // this, `1 ^ 4000000000` would spin through four billion multiplications to
    // arrive at 1. Every other base has |base| ≥ 2, so the loop below leaves
    // the range within 63 steps.
    match base {
        0 => return Some(if exp == 0 { 1 } else { 0 }),
        1 => return Some(1),
        -1 => return Some(if exp % 2 == 0 { 1 } else { -1 }),
        _ => {}
    }
    let mut acc: i64 = 1;
    let mut i = 0;
    while i < exp {
        acc = mul(acc, base)?;
        i += 1;
    }
    Some(acc)
}

/// The `f64` as a Zymbol integer, or `None` if it has no exact integer form in
/// range. Used by the `###` cast and by every reader that turns external
/// numeric data (JSON, a database column) into a `Value::Int`.
#[inline]
pub fn from_f64(v: f64) -> Option<i64> {
    if !v.is_finite() {
        return None;
    }
    let t = v.trunc();
    // `ZY_INT_MAX as f64` rounds up to 2⁶³, which is already outside.
    if t.abs() >= TWO_63 {
        return None;
    }
    Some(t as i64)
}

/// The message an out-of-range binary operation reports, spelled the same way
/// in all four engines: `integer overflow: 9223372036854775807 + 1`.
pub fn overflow_msg(a: i64, op: &str, b: i64) -> String {
    format!("integer overflow: {} {} {}", a, op, b)
}

/// What a piece of text spells, numerically.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Int(i64),
    Float(f64),
    /// Not a number the language can hold — including digits that spell an
    /// integer past the range.
    None,
}

/// Read `text` as a number, by the one rule every engine follows.
///
/// The engines each build their own `Value`, but they must not each decide
/// *what* the text says: this used to be four hand-copied if-chains (one in the
/// tree-walker, three in the VM) that agreed only by luck.
///
/// Text that spells an integer is judged by the integer rules alone. Out of
/// range it is [`Num::None`] and is **not** retried as a float, because a
/// fail-safe reader must never answer with a value the text did not hold:
/// `"9223372036854775809"` is not 9223372036854775808.0. Text with a point or an
/// exponent is a float, where the range does not apply.
///
/// `text` should already be trimmed, and already normalised to ASCII digits if
/// the caller supports other numeral scripts.
pub fn parse(text: &str) -> Num {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return match text.parse::<i64>().ok().filter(|n| in_int_range(*n)) {
            Some(n) => Num::Int(n),
            None => Num::None,
        };
    }
    match text.parse::<f64>() {
        Ok(f) => Num::Float(f),
        Err(_) => Num::None,
    }
}

/// 2⁶³, the first double past the integers.
const TWO_63: f64 = 9_223_372_036_854_775_808.0;

/// Every integer up to here is a double, exactly: 2⁵³.
const TWO_53: u64 = 1 << 53;

/// `a / b` of two Ints, `b` not zero: always a Float (D-01), and the one nearest
/// the quotient. Rounding both operands first would round twice above 2⁵³.
pub fn div(a: i64, b: i64) -> f64 {
    let (n, d) = (a.unsigned_abs(), b.unsigned_abs());
    if n <= TWO_53 && d <= TWO_53 {
        return a as f64 / b as f64;
    }
    // A quotient of 55 bits or more, whose last bit says whether anything is
    // left over: the conversion to `f64` then rounds once, and rightly.
    let bits = |x: u64| 64 - x.leading_zeros();
    let shift = (55 + bits(d)).saturating_sub(bits(n));
    let (n, d) = ((n as u128) << shift, d as u128);
    let q = (n / d) | u128::from(n % d != 0);
    let q = q as f64 / 2f64.powi(shift as i32);
    if (a < 0) != (b < 0) { -q } else { q }
}

/// The order of an Int and a Float, exactly: `a as f64` rounds above 2⁵³ and
/// would call 9007199254740993 equal to 9007199254740992.0 (D-16). `None` when
/// `f` is NaN.
#[inline]
pub fn cmp_int_float(a: i64, f: f64) -> Option<Ordering> {
    if a.unsigned_abs() <= TWO_53 {
        return (a as f64).partial_cmp(&f);
    }
    if f.is_nan() {
        return None;
    }
    if f >= TWO_63 {
        return Some(Ordering::Less);
    }
    if f <= -TWO_63 {
        return Some(Ordering::Greater);
    }
    // In range, so its whole part is an `i64`. What that cuts never decides: a
    // Float past 2⁵³, the only one that can tie with this `a`, has no fraction.
    Some(a.cmp(&(f as i64)))
}

/// `a /! b`, `b` not zero: the quotient cut toward zero, so that `%` is what is
/// left over (D-02). Exact: it never goes through a Float.
pub fn int_div(a: i64, b: i64) -> i64 {
    a / b
}

/// What `/!` says when an operand is a number but not an Int (D-11). The names
/// are the type words, as the rest of the arithmetic family writes them.
pub fn int_div_refusal(left: &str, right: &str) -> String {
    format!("/! requires Int operands: {left}, {right} — use / to divide a Float, or ##! to truncate it first")
}

/// The shortest digits that read back as `x` — the ones `>>` prints — and the
/// power of ten of the first one. `x` is finite and not zero.
fn written_digits(x: f64) -> (Vec<u8>, i64) {
    let (mut digits, exp) = split_scientific(&format!("{:e}", x.abs()));
    if tie_went_up(x, &digits) {
        *digits.last_mut().expect("a digit") -= 1;
    }
    (digits, exp)
}

/// Whether `digits`, the shortest that read back as `x`, are the odd one of two
/// equally near: Rust's formatter takes the higher, and Python and JavaScript
/// the even one — `1250000000000003.25` was `…3.3` in two engines and `…3.2` in
/// the other two (D-19, v0.0.13). Below fifteen digits the shortest is exact.
fn tie_went_up(x: f64, digits: &[u8]) -> bool {
    if digits.len() < 15 || digits.last().is_none_or(|d| d % 2 == 0) {
        return false;
    }
    let exact = format!("{:.*e}", digits.len() + 19, x.abs());
    let mut rest = exact.bytes().filter(|b| *b != b'.').take_while(|b| *b != b'e').skip(digits.len());
    rest.next() == Some(b'5') && rest.all(|b| b == b'0')
}

/// A Float as Zymbol writes it: every digit laid out, never an exponent, the
/// shortest that read back as the same value.
pub fn float_text(f: f64) -> String {
    let mut text = f.to_string();
    if text.len() > 15 && f.is_finite() {
        let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_digit).skip_while(|d| *d == b'0').collect();
        if tie_went_up(f, &digits) {
            let last = text.pop().expect("a digit") as u8;
            text.push(char::from(last - 1));
        }
    }
    text
}

/// The digits and the exponent of what `{:e}` wrote.
fn split_scientific(text: &str) -> (Vec<u8>, i64) {
    let (mantissa, exp) = text.split_once('e').expect("LowerExp writes an exponent");
    let digits = mantissa.bytes().filter(|b| *b != b'.').collect();
    (digits, exp.parse().expect("the exponent is an integer"))
}

/// The first `keep` of `digits`, with a `0` in front for the carry; `round`
/// lets the digit after them carry, a half going up.
fn cut_digits(digits: &[u8], keep: usize, round: bool) -> Vec<u8> {
    let mut kept = Vec::with_capacity(keep + 1);
    kept.push(b'0');
    kept.extend_from_slice(&digits[..keep]);
    if round && digits[keep] >= b'5' {
        let mut i = kept.len() - 1;
        while kept[i] == b'9' {
            kept[i] = b'0';
            i -= 1;
        }
        kept[i] += 1;
    }
    kept
}

/// `x` to `n` decimals: `#.N|x|` rounds (a half away from zero), `#!N|x|` cuts.
///
/// Both read the digits `x` is written with and not the binary value behind
/// them (D-06 and D-08, v0.0.13): `1.005` is stored a hair below what it says,
/// so `#.2` gave `1`; `0.29 * 100` is `28.999999999999996`, so `#!2` gave
/// `0.28`. Mirrored by `decimalsWritten` in `web/src/zymbol/vm/format.js`; both
/// must answer the same bits.
fn decimals_written(x: f64, n: u32, round: bool) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    // Away from the edge — a half for one, a whole for the other — the stored
    // value and the written one go the same way, and `r / m` is the double
    // nearest the decimal: both are exact integers.
    if n <= 15 {
        let m = 10f64.powi(n as i32);
        let t = x.abs() * m;
        if t < (1u64 << 40) as f64 {
            let floor = t.floor();
            let frac = t - floor;
            let clear = if round { (frac - 0.5).abs() > 1e-3 } else { frac > 1e-3 && frac < 1.0 - 1e-3 };
            if clear {
                let r = if round && frac > 0.5 { floor + 1.0 } else { floor };
                return (r / m).copysign(x);
            }
        }
    }
    let (digits, exp) = written_digits(x);
    // How many of the digits stand before the cut, n decimals after the point.
    let keep = exp + 1 + n as i64;
    if keep >= digits.len() as i64 {
        return x;
    }
    if keep < 0 {
        return 0f64.copysign(x);
    }
    let kept = String::from_utf8(cut_digits(&digits, keep as usize, round)).expect("ASCII digits");
    format!("{kept}e-{n}").parse::<f64>().expect("digits and an exponent").copysign(x)
}

/// `#.N|x|` (D-06). See `decimals_written`.
pub fn round_written(x: f64, n: u32) -> f64 {
    decimals_written(x, n, true)
}

/// `#!N|x|` (D-08). See `decimals_written`.
pub fn trunc_written(x: f64, n: u32) -> f64 {
    decimals_written(x, n, false)
}

/// `#^|x|`: scientific notation with the digits `x` is written with.
pub fn sci_text(x: f64) -> String {
    if !x.is_finite() || x == 0.0 {
        return format!("{x:e}");
    }
    let (digits, _) = written_digits(x);
    sci_written(x, digits.len() as u32 - 1, true)
}

/// `#^.N|x|` (`round`) and `#^!N|x|`: scientific notation with `n` decimals,
/// from the written digits, by the same two rules (D-08, D-09). Mirrored by
/// `sciWritten` in `format.js`.
pub fn sci_written(x: f64, n: u32, round: bool) -> String {
    if !x.is_finite() {
        return format!("{x:e}");
    }
    let written = if x == 0.0 { (vec![b'0'], 0) } else { written_digits(x) };
    sci_digits(x < 0.0, written, n, round)
}

/// [`sci_written`] of an Int, from its own digits: above 2⁵³ the nearest double
/// writes others.
pub fn sci_written_int(v: i64, n: u32, round: bool) -> String {
    sci_digits(v < 0, split_scientific(&format!("{:e}", v.unsigned_abs())), n, round)
}

/// `#,|v|` of an Int: its digits in threes, and `decimals` zeros after the point.
pub fn thousands_int(v: i64, decimals: u32) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() * 4 / 3 + 3 + decimals as usize);
    if v < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if decimals > 0 {
        out.push('.');
        out.extend(std::iter::repeat_n('0', decimals as usize));
    }
    out
}

fn sci_digits(negative: bool, written: (Vec<u8>, i64), n: u32, round: bool) -> String {
    let n = n as usize;
    let (mut digits, mut exp) = written;
    if digits.len() > n + 1 {
        let kept = cut_digits(&digits, n + 1, round);
        if kept[0] == b'0' {
            digits = kept[1..].to_vec();
        } else {
            digits = kept[..n + 1].to_vec();
            exp += 1;
        }
    }
    digits.resize(n + 1, b'0');
    let mut out = String::with_capacity(n + 8);
    if negative {
        out.push('-');
    }
    out.push(digits[0] as char);
    if n > 0 {
        out.push('.');
        out.extend(digits[1..].iter().map(|d| *d as char));
    }
    out.push_str(&format!("e{exp}"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_range_is_symmetric_and_64_bits_wide() {
        assert_eq!(ZY_INT_MAX, 9_223_372_036_854_775_807);
        assert_eq!(ZY_INT_MIN, -ZY_INT_MAX);
        assert!(in_int_range(ZY_INT_MAX));
        assert!(in_int_range(ZY_INT_MIN));
        // The one i64 that is not a Zymbol integer: it has no negation.
        assert!(!in_int_range(i64::MIN));
    }

    #[test]
    fn comparing_with_a_float_does_not_round() {
        use std::cmp::Ordering::*;
        let p53 = 9_007_199_254_740_992i64;
        assert_eq!(cmp_int_float(p53 + 1, p53 as f64), Some(Greater));
        assert_eq!(cmp_int_float(p53, p53 as f64), Some(Equal));
        assert_eq!(cmp_int_float(-p53 - 1, -(p53 as f64)), Some(Less));
        assert_eq!(cmp_int_float(ZY_INT_MAX, ZY_INT_MAX as f64), Some(Less));
        assert_eq!(cmp_int_float(ZY_INT_MIN, ZY_INT_MIN as f64), Some(Greater));
        assert_eq!(cmp_int_float(ZY_INT_MAX, f64::NEG_INFINITY), Some(Greater));
        assert_eq!(cmp_int_float(3, 3.5), Some(Less));
        assert_eq!(cmp_int_float(-3, -3.5), Some(Greater));
        assert_eq!(cmp_int_float(1, f64::NAN), None);
        assert_eq!(cmp_int_float(ZY_INT_MAX, f64::NAN), None);
    }

    #[test]
    fn dividing_large_ints_rounds_once() {
        // Python's `int / int`, which is correctly rounded.
        assert_eq!(div(10, 3), 10.0 / 3.0);
        assert_eq!(div(9_007_199_254_740_993, 1), 9_007_199_254_740_992.0);
        assert_eq!(div(ZY_INT_MAX, ZY_INT_MAX), 1.0);
        assert_eq!(div(ZY_INT_MAX, ZY_INT_MIN), -1.0);
        assert_eq!(div(9_007_199_254_740_993, 9_007_199_254_740_993), 1.0);
        assert_eq!(div(1, ZY_INT_MAX), 1.084_202_172_485_504_4e-19);
        assert_eq!(div(0, ZY_INT_MAX), 0.0);
    }

    #[test]
    fn a_tie_between_two_shortest_texts_is_even() {
        // `repr` in Python.
        assert_eq!(float_text(1_250_000_000_000_003.25), "1250000000000003.2");
        assert_eq!(float_text(-271_359_666_802_062.125), "-271359666802062.12");
        assert_eq!(float_text(1_250_000_000_000_003.75), "1250000000000003.8");
        assert_eq!(float_text(0.1), "0.1");
        assert_eq!(float_text(5e-324).len(), 326);
        assert_eq!(float_text(1e21), "1000000000000000000000");
        assert_eq!(float_text(f64::NEG_INFINITY), "-inf");
        assert_eq!(float_text(-0.0), "-0");
        assert_eq!(sci_written(1_250_000_000_000_003.25, 20, true), "1.25000000000000320000e15");
    }

    #[test]
    fn an_int_is_formatted_by_its_own_digits() {
        assert_eq!(thousands_int(9_007_199_254_740_993, 0), "9,007,199,254,740,993");
        assert_eq!(thousands_int(-1234, 2), "-1,234.00");
        assert_eq!(thousands_int(999, 0), "999");
        assert_eq!(sci_written_int(ZY_INT_MAX, 3, true), "9.223e18");
        assert_eq!(sci_written_int(-1250, 1, true), "-1.3e3");
        assert_eq!(sci_written_int(-1250, 1, false), "-1.2e3");
        assert_eq!(sci_written_int(0, 2, true), "0.00e0");
        assert_eq!(sci_written_int(9_007_199_254_740_993, 15, true), "9.007199254740993e15");
    }

    #[test]
    fn add_sub_stop_at_the_edge() {
        assert_eq!(add(ZY_INT_MAX - 1, 1), Some(ZY_INT_MAX));
        assert_eq!(add(ZY_INT_MAX, 1), None);
        assert_eq!(sub(ZY_INT_MIN, 1), None);
        // −2⁶³ is an i64 the addition reaches without overflowing.
        assert_eq!(add(ZY_INT_MIN, -1), None);
    }

    #[test]
    fn negation_is_total() {
        assert_eq!(neg(ZY_INT_MAX), Some(ZY_INT_MIN));
        assert_eq!(neg(ZY_INT_MIN), Some(ZY_INT_MAX));
    }

    #[test]
    fn pow_catches_the_case_that_started_this() {
        assert_eq!(pow(10, 15), Some(1_000_000_000_000_000));
        assert_eq!(pow(10, 20), None);
        assert_eq!(pow(2, 63), None);
        assert_eq!(pow(-2, 63), None);
        assert_eq!(pow(2, 62), Some(4_611_686_018_427_387_904));
        assert_eq!(pow(0, 0), Some(1));
        assert_eq!(pow(-2, 3), Some(-8));
        // The bases that short-circuit: answered, not looped four billion times.
        assert_eq!(pow(1, u32::MAX), Some(1));
        assert_eq!(pow(-1, u32::MAX), Some(-1));
        assert_eq!(pow(-1, u32::MAX - 1), Some(1));
        assert_eq!(pow(0, u32::MAX), Some(0));
        // An intermediate that wraps i64 back into range must still be None.
        assert_eq!(pow(3, 41), None);
    }

    #[test]
    fn f64_conversion_rejects_what_it_cannot_hold() {
        assert_eq!(from_f64(42.9), Some(42));
        assert_eq!(from_f64(-42.9), Some(-42));
        // The largest double below 2⁶³ is an integer; 2⁶³ is not.
        assert_eq!(from_f64(9_223_372_036_854_774_784.0), Some(9_223_372_036_854_774_784));
        assert_eq!(from_f64(9_223_372_036_854_775_808.0), None);
        assert_eq!(from_f64(-9_223_372_036_854_775_808.0), None);
        assert_eq!(from_f64(1e300), None);
        assert_eq!(from_f64(f64::INFINITY), None);
        assert_eq!(from_f64(f64::NAN), None);
    }

    #[test]
    fn parse_reads_integers_by_the_integer_rules() {
        assert_eq!(parse("42"), Num::Int(42));
        assert_eq!(parse("-42"), Num::Int(-42));
        assert_eq!(parse("+42"), Num::Int(42));
        assert_eq!(parse("9007199254740993"), Num::Int(9_007_199_254_740_993));
        assert_eq!(parse("9223372036854775807"), Num::Int(ZY_INT_MAX));
        // Out of range: None, and specifically *not* a float. The old chains
        // fell through to `parse::<f64>()` and answered 9223372036854775808.0.
        assert_eq!(parse("9223372036854775808"), Num::None);
        assert_eq!(parse("-9223372036854775808"), Num::None);
        assert_eq!(parse("99999999999999999999999"), Num::None);
    }

    #[test]
    fn parse_reads_floats_and_refuses_the_rest() {
        assert_eq!(parse("4.5"), Num::Float(4.5));
        assert_eq!(parse("1e300"), Num::Float(1e300));
        assert_eq!(parse("-0.5"), Num::Float(-0.5));
        assert_eq!(parse("abc"), Num::None);
        assert_eq!(parse(""), Num::None);
        assert_eq!(parse("-"), Num::None);
        assert_eq!(parse("12abc"), Num::None);
    }

    #[test]
    fn the_message_is_the_one_the_other_engines_spell() {
        assert_eq!(overflow_msg(ZY_INT_MAX, "+", 1), "integer overflow: 9223372036854775807 + 1");
    }
}

/// `0x|n|`, `0b|n|`, `0o|n|`, `0d|n|` on an integer or a character: the prefix
/// and the digits of the value, never fewer than one byte takes in that base —
/// `0x41`, `0o101`, `0b01000001` — and the decimal as it is read, `0d65` (D-23,
/// decided by the author 2026-11-24). A byte is a Char from 0x00 to 0xFF, so
/// the 256 of them line up in a column in hexadecimal, octal and binary; a
/// larger value takes the digits it needs, `0x20AC`. Until v0.0.12 `0x` and
/// `0d` were padded to four, the width of a code point, and `0b` and `0o` were
/// not padded at all. A negative one carries its sign
/// in front — `-0xFF`, as Python's `hex(-255)` is `-0xff` (GLB-136, decided
/// by the author 2026-10-16). The two Rust engines printed the two's complement
/// of an `i64`, a width this model does not have, and zyjs put the sign inside
/// the padding (`0x0-FF`).
pub fn base_string(n: i64, radix: u32) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let m = n.unsigned_abs();
    match radix {
        2 => format!("{sign}0b{m:08b}"),
        8 => format!("{sign}0o{m:03o}"),
        10 => format!("{sign}0d{m}"),
        _ => format!("{sign}0x{m:02X}"),
    }
}

/// The name of a radix as a reader writes it: `hexadecimal`, not `base-16`.
pub fn radix_name(radix: u32) -> &'static str {
    match radix {
        2 => "binary",
        8 => "octal",
        10 => "decimal",
        _ => "hexadecimal",
    }
}

/// The base a text names by its prefix — `0x`, `0d`, `0o`, `0b`, either case —
/// and the digits after it.
fn strip_base_prefix(text: &str) -> Option<(u32, &str)> {
    let b = text.as_bytes();
    if b.len() < 2 || b[0] != b'0' {
        return None;
    }
    let radix = match b[1] {
        b'x' | b'X' => 16,
        b'd' | b'D' => 10,
        b'o' | b'O' => 8,
        b'b' | b'B' => 2,
        _ => return None,
    };
    Some((radix, &text[2..]))
}

/// What reading a text in a base failed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BaseTextError {
    /// No digits, or a digit that is not one of this radix. `digits` is the
    /// text after its sign and its prefix.
    Parse { radix: u32, digits: String },
    /// The digits name a number past ±(2⁶³ − 1).
    Range { digits: String },
}

impl BaseTextError {
    /// The error family and the message — one wording for every engine.
    pub fn family_and_message(&self) -> (&'static str, String) {
        match self {
            BaseTextError::Parse { radix, digits } => (
                "Parse",
                format!("failed to parse '{}' as {} number", digits, radix_name(*radix)),
            ),
            BaseTextError::Range { digits } => (
                "Range",
                format!("integer overflow: '{}' is past the integer range", digits),
            ),
        }
    }
}

/// Read a text written in a base (D-25, decided by the author 2026-11-24).
///
/// The text may carry a sign and any of the four prefixes, so it reads back
/// what `base_string` writes: `"0x41"`, `"-0x01"`, `"0b01000001"`, `"0d65"`.
/// Without a prefix the digits are read in `default_radix` — the base of the
/// door that reads them: `0x|"41"|` is `"0x41"`, `|"65"|` is `'A'`. Blanks
/// around the text are ignored, as `#|…|` ignores them.
pub fn parse_base_text(text: &str, default_radix: u32) -> Result<i64, BaseTextError> {
    let t = text.trim();
    let (negative, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (radix, digits) = strip_base_prefix(rest).unwrap_or((default_radix, rest));
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return Err(BaseTextError::Parse { radix, digits: digits.to_string() });
    }
    let range = || BaseTextError::Range { digits: digits.to_string() };
    let m = i64::from_str_radix(digits, radix).map_err(|_| range())?;
    let n = if negative { -m } else { m };
    if in_int_range(n) { Ok(n) } else { Err(range()) }
}

/// `#|…|` on a text that names its base by a prefix: `#|"0x41"|` is 65 (D-25).
/// `None` when the text has no prefix or its digits do not read, so the
/// caller goes on to the decimal reading and, failing that, hands the text back.
pub fn parse_prefixed(text: &str) -> Option<i64> {
    let t = text.trim();
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
    strip_base_prefix(unsigned)?;
    parse_base_text(t, 10).ok()
}

#[cfg(test)]
mod base_string_tests {
    use super::base_string;

    #[test]
    fn signed_and_padded() {
        assert_eq!(base_string(255, 16), "0xFF");
        assert_eq!(base_string(-255, 16), "-0xFF");
        assert_eq!(base_string(-1, 10), "-0d1");
        assert_eq!(base_string(-5, 2), "-0b00000101");
        assert_eq!(base_string(8, 8), "0o010");
        assert_eq!(base_string(0, 16), "0x00");
    }

    #[test]
    fn a_text_in_a_base_reads_back_what_base_string_writes() {
        use super::{parse_base_text, parse_prefixed, BaseTextError};
        for n in [0i64, 1, 65, 255, 256, 0x20AC, -1, -255] {
            for radix in [2, 8, 10, 16] {
                assert_eq!(parse_base_text(&base_string(n, radix), 16), Ok(n));
            }
        }
        assert_eq!(parse_base_text("41", 16), Ok(65));
        assert_eq!(parse_base_text("65", 10), Ok(65));
        assert_eq!(parse_base_text("0b01000001", 10), Ok(65));
        assert_eq!(parse_base_text(" 0X41 ", 2), Ok(65));
        assert_eq!(
            parse_base_text("0b012", 16),
            Err(BaseTextError::Parse { radix: 2, digits: "012".into() })
        );
        assert_eq!(parse_base_text("", 16), Err(BaseTextError::Parse { radix: 16, digits: "".into() }));
        assert!(matches!(parse_base_text("0xFFFFFFFFFFFFFFFFFF", 10), Err(BaseTextError::Range { .. })));
        assert!(matches!(parse_base_text("0x8000000000000000", 10), Err(BaseTextError::Range { .. })));
        assert_eq!(parse_prefixed("0x1F0000"), Some(0x1F0000));
        assert_eq!(parse_prefixed("-0b101"), Some(-5));
        assert_eq!(parse_prefixed("65"), None);
        assert_eq!(parse_prefixed("0xZZ"), None);
    }

    #[test]
    fn never_less_than_a_byte() {
        for (n, x, d, o, b) in [
            (0, "0x00", "0d0", "0o000", "0b00000000"),
            (65, "0x41", "0d65", "0o101", "0b01000001"),
            (255, "0xFF", "0d255", "0o377", "0b11111111"),
            (256, "0x100", "0d256", "0o400", "0b100000000"),
            (0x20AC, "0x20AC", "0d8364", "0o20254", "0b10000010101100"),
        ] {
            assert_eq!(base_string(n, 16), x);
            assert_eq!(base_string(n, 10), d);
            assert_eq!(base_string(n, 8), o);
            assert_eq!(base_string(n, 2), b);
        }
    }
}

#[cfg(test)]
mod round_written_tests {
    use super::{round_written, sci_written, trunc_written};

    #[test]
    fn rounding_reads_the_written_digits() {
        for (x, n, want) in [
            (1.005, 2, 1.01), (2.675, 2, 2.68), (0.285, 2, 0.29), (1.115, 2, 1.12),
            (-1.005, 2, -1.01), (0.5, 0, 1.0), (2.5, 0, 3.0), (-2.5, 0, -3.0),
            (9.995, 2, 10.0), (0.05, 1, 0.1), (0.049, 1, 0.0), (0.004, 2, 0.0),
            (1.5, 400, 1.5), (1e300, 2, 1e300), (1e-300, 2, 0.0), (123456789.125, 2, 123456789.13),
            (9007199254740991.0, 2, 9007199254740991.0), (1.23456789, 20, 1.23456789),
        ] {
            assert_eq!(round_written(x, n), want, "#.{n}|{x}|");
        }
        assert!(round_written(-0.001, 2).is_sign_negative());
        assert!(round_written(f64::NAN, 2).is_nan());
    }

    /// The short cut and the digits must agree wherever both apply.
    #[test]
    fn rounding_short_cut_agrees_with_the_digits() {
        for k in 0..200_000u64 {
            let x = (k * 7919 % 10_000_000) as f64 / 10_000.0;
            for n in 0..4u32 {
                let r = round_written(x, n);
                let int = (k * 7919 % 10_000_000) as u128;
                let unit = 10u128.pow(4 - n);
                let want = (int + unit / 2) / unit;
                assert_eq!(r, want as f64 / 10f64.powi(n as i32), "#.{n}|{x}|");
            }
        }
    }

    #[test]
    fn truncating_reads_the_written_digits() {
        for (x, n, want) in [
            (0.29, 2, 0.29), (1.15, 2, 1.15), (4.35, 2, 4.35), (8.2, 2, 8.2), (-0.29, 2, -0.29),
            (19.879, 2, 19.87), (2.999, 0, 2.0), (0.0099, 2, 0.0), (1e300, 2, 1e300), (1.5, 400, 1.5),
        ] {
            assert_eq!(trunc_written(x, n), want, "#!{n}|{x}|");
        }
        for k in 0..200_000u64 {
            let int = k * 7919 % 10_000_000;
            let x = int as f64 / 10_000.0;
            for n in 0..4u32 {
                let want = (int / 10u64.pow(4 - n)) as f64 / 10f64.powi(n as i32);
                assert_eq!(trunc_written(x, n), want, "#!{n}|{x}|");
            }
        }
    }

    #[test]
    fn scientific_reads_the_written_digits() {
        for (x, n, round, want) in [
            (1.25, 1, true, "1.3e0"), (1.005, 2, true, "1.01e0"), (9.96, 1, true, "1.0e1"),
            (2.5, 0, true, "3e0"), (0.0, 2, true, "0.00e0"), (12.0, 3, true, "1.200e1"),
            (1.999, 2, false, "1.99e0"), (7.9, 0, false, "7e0"), (-2.71828, 3, false, "-2.718e0"),
            (0.00029, 1, false, "2.9e-4"), (1e300, 4, true, "1.0000e300"),
        ] {
            assert_eq!(sci_written(x, n, round), want, "{x} {n}");
        }
    }
}
