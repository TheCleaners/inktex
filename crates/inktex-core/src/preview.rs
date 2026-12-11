//! Readable previews of LaTeX candidates, as one line of Unicode text.
//!
//! The pads show a candidate as `½` or `x² + 1` rather than `\frac{1}{2}`
//! or `x^{2}+1`. The preview is for reading only: what is committed is
//! still the candidate. It uses the TeX mode symbol table, Unicode
//! superscripts, subscripts and combining accents, and a few layout rules
//! (`a/b` for fractions, `√(…)` for roots). Anything it cannot show stays
//! as LaTeX, so a preview never hides part of a formula.

use crate::symbols::SymbolTable;
use crate::tex::{accent, is_combining};

/// Deeper nesting than this is shown as written.
const MAX_DEPTH: usize = 32;

/// The preview of `latex`.
pub fn preview(latex: &str) -> String {
    let nodes = parse(latex, &mut latex.char_indices().peekable(), 0);
    let mut out = Renderer {
        table: SymbolTable::builtin(),
    }
    .seq(&nodes);
    // Spacing commands may leave runs of spaces.
    let mut collapsed = String::with_capacity(out.len());
    for c in out.drain(..) {
        if !(c == ' ' && (collapsed.is_empty() || collapsed.ends_with(' '))) {
            collapsed.push(c);
        }
    }
    collapsed.trim_end().to_owned()
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Char(char),
    /// `\name`, or `\` followed by one non-letter (`\{`, `\,`).
    Command(String),
    Group(Vec<Node>),
    /// A group nested too deeply to render: shown as written.
    Raw(String),
    Sup,
    Sub,
}

type Chars<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

/// Parses until the end, or until the `}` closing the current group.
fn parse(src: &str, chars: &mut Chars, depth: usize) -> Vec<Node> {
    let mut nodes = Vec::new();
    while let Some((at, c)) = chars.next() {
        match c {
            '}' if depth > 0 => return nodes,
            '{' if depth >= MAX_DEPTH => {
                let mut level = 1;
                let mut end = src.len();
                for (i, c) in chars.by_ref() {
                    level += match c {
                        '{' => 1,
                        '}' => -1,
                        _ => 0,
                    };
                    if level == 0 {
                        end = i + 1;
                        break;
                    }
                }
                nodes.push(Node::Raw(src[at..end].to_owned()));
            }
            '{' => nodes.push(Node::Group(parse(src, chars, depth + 1))),
            '^' => nodes.push(Node::Sup),
            '_' => nodes.push(Node::Sub),
            '\\' => {
                let mut name = String::new();
                while let Some(&(_, c)) = chars.peek() {
                    if !c.is_ascii_alphabetic() {
                        break;
                    }
                    name.push(c);
                    chars.next();
                }
                if name.is_empty()
                    && let Some((_, c)) = chars.next()
                {
                    name.push(c);
                }
                nodes.push(Node::Command(name));
            }
            c if c.is_whitespace() => {}
            c => nodes.push(Node::Char(c)),
        }
    }
    nodes
}

struct Renderer {
    table: &'static SymbolTable,
}

impl Renderer {
    fn seq(&self, nodes: &[Node]) -> String {
        let mut out = String::new();
        let mut rest = nodes;
        while let Some((node, tail)) = rest.split_first() {
            rest = tail;
            match node {
                Node::Char(c) => out.push(*c),
                Node::Raw(s) => out.push_str(s),
                Node::Group(inner) => out.push_str(&self.seq(inner)),
                Node::Sup | Node::Sub => {
                    let sup = *node == Node::Sup;
                    let (arg, tail) = take_arg(rest);
                    rest = tail;
                    out.push_str(&self.script(sup, arg));
                }
                Node::Command(name) => {
                    let (text, tail) = self.command(name, rest);
                    rest = tail;
                    out.push_str(&text);
                }
            }
        }
        out
    }

    /// One argument, rendered: a group's contents, or a single node.
    fn arg(&self, arg: Option<&Node>) -> String {
        match arg {
            Some(Node::Group(inner)) => self.seq(inner),
            Some(node) => self.seq(std::slice::from_ref(node)),
            None => String::new(),
        }
    }

    fn script(&self, sup: bool, arg: Option<&Node>) -> String {
        let text = self.arg(arg);
        let prefix = if sup { "\\^" } else { "\\_" };
        let converted: Option<String> = text
            .chars()
            .map(|c| self.table.get(&format!("{prefix}{c}")))
            .collect();
        match converted {
            Some(s) if !text.is_empty() => s,
            _ => {
                let marker = if sup { '^' } else { '_' };
                if text.chars().count() == 1 {
                    format!("{marker}{text}")
                } else {
                    format!("{marker}({text})")
                }
            }
        }
    }

    /// A command and the arguments it takes from `rest`.
    fn command<'n>(&self, name: &str, rest: &'n [Node]) -> (String, &'n [Node]) {
        match name {
            "frac" | "dfrac" | "tfrac" => {
                let (num, rest) = take_arg(rest);
                let (den, rest) = take_arg(rest);
                (self.fraction(&self.arg(num), &self.arg(den)), rest)
            }
            "sqrt" => {
                let (index, rest) = take_optional(rest);
                let (arg, rest) = take_arg(rest);
                let index = index.map(|nodes| self.seq(nodes));
                (root(index.as_deref(), &self.arg(arg), self), rest)
            }
            // Sizing and delimiters: the delimiter that follows is shown.
            "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl"
            | "Bigr" | "biggl" | "biggr" | "Biggl" | "Biggr" | "displaystyle" | "textstyle"
            | "limits" | "nolimits" => (String::new(), rest),
            "." => (String::new(), rest),
            "," | ";" | ":" | " " | "quad" | "qquad" | "\\" => (" ".into(), rest),
            "!" => (String::new(), rest),
            "{" | "}" | "%" | "$" | "&" | "#" | "_" => (name.into(), rest),
            // Operators with limits, and function names: their scripts,
            // then a space before what they apply to.
            "int" | "iint" | "iiint" | "oint" | "sum" | "prod" | "coprod" | "bigcup" | "bigcap"
            | "lim" | "limsup" | "liminf" | "max" | "min" | "sup" | "inf" | "sin" | "cos"
            | "tan" | "cot" | "sec" | "csc" | "arcsin" | "arccos" | "arctan" | "sinh" | "cosh"
            | "tanh" | "log" | "ln" | "lg" | "exp" | "det" | "dim" | "ker" | "deg" | "gcd"
            | "arg" | "Pr" => {
                let mut shown = self
                    .table
                    .get(&format!("\\{name}"))
                    .map_or_else(|| name.to_owned(), str::to_owned);
                let mut rest = rest;
                while let Some((script @ (Node::Sup | Node::Sub), tail)) = rest.split_first() {
                    let (arg, tail) = take_arg(tail);
                    shown.push_str(&self.script(*script == Node::Sup, arg));
                    rest = tail;
                }
                if !rest.is_empty() {
                    shown.push(' ');
                }
                (shown, rest)
            }
            "mathbb" => self.alphabet("bb", rest),
            "mathbf" | "boldsymbol" | "bm" => self.alphabet("bf", rest),
            "mathcal" | "mathscr" => self.alphabet("scr", rest),
            "mathfrak" => self.alphabet("frak", rest),
            "mathrm" | "mathit" | "mathsf" | "mathtt" | "text" | "textrm" | "textit" | "textbf"
            | "mbox" | "operatorname" => {
                let (arg, rest) = take_arg(rest);
                (self.arg(arg), rest)
            }
            _ => match self.table.get(&format!("\\{name}")) {
                Some(combining) if is_combining(combining) => {
                    let (arg, rest) = take_arg(rest);
                    let text = self.arg(arg);
                    let shown =
                        accent(&text, combining).unwrap_or_else(|| format!("\\{name}{{{text}}}"));
                    (shown, rest)
                }
                Some(symbol) => (symbol.into(), rest),
                // Not known: as written, arguments included.
                None => {
                    let mut shown = format!("\\{name}");
                    let mut rest = rest;
                    while let Some((Node::Group(inner), tail)) = rest.split_first() {
                        shown.push('{');
                        shown.push_str(&self.seq(inner));
                        shown.push('}');
                        rest = tail;
                    }
                    (shown, rest)
                }
            },
        }
    }

    /// `\mathbb{R}` and the like, letter by letter.
    fn alphabet<'n>(&self, prefix: &str, rest: &'n [Node]) -> (String, &'n [Node]) {
        let (arg, rest) = take_arg(rest);
        let text = self
            .arg(arg)
            .chars()
            .map(|c| {
                self.table
                    .get(&format!("\\{prefix}{c}"))
                    .map_or_else(|| c.to_string(), str::to_owned)
            })
            .collect();
        (text, rest)
    }

    fn fraction(&self, num: &str, den: &str) -> String {
        let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        if digits(num) && digits(den) {
            if let Some(v) = vulgar(num, den) {
                return v.into();
            }
            let sup: Option<String> = num
                .chars()
                .map(|c| self.table.get(&format!("\\^{c}")))
                .collect();
            let sub: Option<String> = den
                .chars()
                .map(|c| self.table.get(&format!("\\_{c}")))
                .collect();
            if let (Some(sup), Some(sub)) = (sup, sub) {
                return format!("{sup}⁄{sub}");
            }
        }
        format!("{}/{}", atom(num), atom(den))
    }
}

/// `x` or `(x + 1)`: parentheses unless `s` reads as one unit.
fn atom(s: &str) -> String {
    let single = s.chars().count() == 1;
    let number = !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.');
    if single || number {
        s.to_owned()
    } else {
        format!("({s})")
    }
}

fn root(index: Option<&str>, arg: &str, r: &Renderer) -> String {
    let sign = match index {
        None | Some("2") => "√".to_owned(),
        Some("3") => "∛".to_owned(),
        Some("4") => "∜".to_owned(),
        Some(n) => {
            let sup: Option<String> = n.chars().map(|c| r.table.get(&format!("\\^{c}"))).collect();
            format!("{}√", sup.unwrap_or_else(|| format!("({n})")))
        }
    };
    format!("{sign}{}", atom(arg))
}

/// The precomposed fraction for `num/den`, if Unicode has one.
fn vulgar(num: &str, den: &str) -> Option<&'static str> {
    Some(match (num, den) {
        ("1", "2") => "½",
        ("1", "3") => "⅓",
        ("2", "3") => "⅔",
        ("1", "4") => "¼",
        ("3", "4") => "¾",
        ("1", "5") => "⅕",
        ("2", "5") => "⅖",
        ("3", "5") => "⅗",
        ("4", "5") => "⅘",
        ("1", "6") => "⅙",
        ("5", "6") => "⅚",
        ("1", "7") => "⅐",
        ("1", "8") => "⅛",
        ("3", "8") => "⅜",
        ("5", "8") => "⅝",
        ("7", "8") => "⅞",
        ("1", "9") => "⅑",
        ("1", "10") => "⅒",
        _ => return None,
    })
}

/// The next argument: a group or a single node (`\frac12`, `x^2`).
fn take_arg(rest: &[Node]) -> (Option<&Node>, &[Node]) {
    match rest.split_first() {
        Some((node, tail)) => (Some(node), tail),
        None => (None, rest),
    }
}

/// An optional `[…]` argument (`\sqrt[3]{x}`).
fn take_optional(rest: &[Node]) -> (Option<&[Node]>, &[Node]) {
    if rest.first() != Some(&Node::Char('[')) {
        return (None, rest);
    }
    match rest.iter().position(|n| *n == Node::Char(']')) {
        Some(end) => (Some(&rest[1..end]), &rest[end + 1..]),
        None => (None, rest),
    }
}

#[cfg(test)]
mod tests {
    use super::preview;

    #[test]
    fn previews() {
        for (latex, shown) in [
            ("x+1", "x+1"),
            ("x^{2}", "x²"),
            ("x^2+y^{10}", "x²+y¹⁰"),
            ("a_{i}", "aᵢ"),
            ("a=b", "a=b"),
            ("\\frac{1}{2}", "½"),
            ("\\frac12", "½"),
            ("\\frac{17}{23}", "¹⁷⁄₂₃"),
            ("\\frac{x}{y}", "x/y"),
            ("\\frac{x+1}{2}", "(x+1)/2"),
            ("\\frac{a}{b+c}", "a/(b+c)"),
            ("\\sqrt{x}", "√x"),
            ("\\sqrt{x+1}", "√(x+1)"),
            ("\\sqrt[3]{8}", "∛8"),
            ("\\sqrt[n]{x}", "ⁿ√x"),
            ("\\alpha + \\beta", "α+β"),
            ("\\int_{0}^{\\infty} e^{-x}\\,dx", "∫₀^∞ e⁻ˣ dx"),
            ("\\sum_{i=1}^{n} i", "∑ᵢ₌₁ⁿ i"),
            ("\\left( a \\right)", "(a)"),
            ("\\mathbb{R}", "ℝ"),
            ("\\hat{x}", "x̂"),
            ("\\mathrm{d}x", "dx"),
            ("x^{\\alpha}", "x^α"),
            ("x^{\\alpha+1}", "x^(α+1)"),
            ("\\sin x+\\log_{2} n", "sin x+log₂ n"),
            ("\\lim_{x \\to 0} f", "lim_(x→0) f"),
            ("\\overline{AB}", "\\overline{AB}"),
            ("\\hat{xy}", "\\hat{xy}"),
            ("", ""),
            ("}{", "}"),
            ("\\", "\\"),
            ("x^", "x^()"),
        ] {
            assert_eq!(preview(latex), shown, "{latex}");
        }
    }

    #[test]
    fn deep_nesting_is_shown_as_written() {
        let deep = format!("{}x{}", "{".repeat(100), "}".repeat(100));
        let shown = preview(&deep);
        assert!(shown.contains('x'));
        assert!(shown.contains('{'));
    }

    #[test]
    fn never_panics() {
        use proptest::prelude::*;
        proptest!(|(s in "[\\\\{}^_a-z0-9\\[\\] ]{0,40}")| {
            let _ = preview(&s);
        });
    }
}
