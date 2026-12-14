//! A formula drawn as an image, for candidates picked with Shift: what the
//! renderers are given and how their output is sized. The pad runs the
//! renderers (LaTeX with dvipng and dvisvgm, or MathJax under node); this
//! is the part that needs no programs.

/// The LaTeX document that typesets `latex` alone, as display math, on a
/// page cropped to it (`dvipng -T tight`, `dvisvgm --exact-bbox`).
pub fn latex_document(latex: &str) -> String {
    format!(
        "\\documentclass[12pt]{{article}}\n\
         \\usepackage{{amsmath,amssymb}}\n\
         \\pagestyle{{empty}}\n\
         \\begin{{document}}\n\
         $\\displaystyle {}$\n\
         \\end{{document}}\n",
        latex.trim()
    )
}

/// Whether `latex` is safe to hand to the renderers as a formula: it cannot
/// end the math or the document early, nor read or write files (TeX runs
/// with those restricted too; this keeps a stray command from reaching
/// them at all).
pub fn safe(latex: &str) -> bool {
    const REFUSED: &[&str] = &[
        "\\end{document}",
        "\\input",
        "\\include",
        "\\openin",
        "\\openout",
        "\\write",
        "\\read",
        "\\immediate",
        "\\special",
        "\\catcode",
        "\\csname",
        "\\def",
        "\\let",
        // ^^5c is a backslash: ^^5cinput would be \input.
        "^^",
    ];
    !latex.contains('$') && !REFUSED.iter().any(|r| latex.contains(r))
}

/// MathJax sizes its SVG in `ex`, which image programs read differently:
/// the same SVG with its width and height in pixels, `px_per_ex` to the
/// ex. `None` when the SVG has no sizes in ex.
pub fn mathjax_svg_in_pixels(svg: &str, px_per_ex: f64) -> Option<String> {
    let mut out = svg.to_owned();
    for attr in ["width", "height"] {
        let key = format!("{attr}=\"");
        let start = out.find(&key)? + key.len();
        let end = start + out[start..].find('"')?;
        let ex: f64 = out[start..end].strip_suffix("ex")?.parse().ok()?;
        let px = format!("{:.1}px", ex * px_per_ex);
        out.replace_range(start..end, &px);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_holds_the_formula_alone() {
        let doc = latex_document(" \\frac{1}{2} ");
        assert!(doc.contains("$\\displaystyle \\frac{1}{2}$"));
        assert!(doc.starts_with("\\documentclass") && doc.ends_with("\\end{document}\n"));
    }

    #[test]
    fn refuses_what_could_leave_the_formula() {
        assert!(safe("\\frac{a}{b} + \\sqrt{x^2}"));
        assert!(safe("x^{2^3} \\left( \\leftarrow \\right)"));
        assert!(safe("\\begin{pmatrix} 1 & 2 \\end{pmatrix}"));
        for bad in [
            "x$ \\end{document}",
            "\\input{/etc/passwd}",
            "\\immediate\\write18{ls}",
            "\\def\\x{y}",
            "a $ b",
            "x^^5cinput{secret}",
        ] {
            assert!(!safe(bad), "{bad}");
        }
    }

    #[test]
    fn mathjax_sizes_become_pixels() {
        let svg = r#"<svg style="vertical-align: -0.5ex" width="5.25ex" height="2ex" viewBox="0 0 10 10"></svg>"#;
        let px = mathjax_svg_in_pixels(svg, 20.0).unwrap();
        assert!(
            px.contains(r#"width="105.0px""#) && px.contains(r#"height="40.0px""#),
            "{px}"
        );
        assert!(
            px.contains("vertical-align: -0.5ex"),
            "only the sizes change"
        );
        assert_eq!(
            mathjax_svg_in_pixels(r#"<svg width="10" height="2">"#, 20.0),
            None
        );
    }
}
