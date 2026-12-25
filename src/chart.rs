//! Charts in a research report: the small part of Mermaid's `xychart` that a bar or line chart of
//! one series needs. The report keeps the Mermaid text, so other Markdown viewers draw it too;
//! anything this cannot read stays a code block.

/// How the Lead writes one. Goes into every prompt that asks for a report.
pub const CHART_RULE: &str = "Charts: when the answer rests on comparing three or more measured numbers, or on a change over time, you may add a chart next to the text that cites them, at most three in the report. Write a bar chart (comparison) or a line chart (over time) as:\n\
```mermaid\n\
xychart-beta\n\
    title \"What is measured, with its unit\"\n\
    x-axis [\"First\", \"Second\", \"Third\"]\n\
    bar [120, 85, 40]\n\
```\n\
One series per chart (`bar` or `line`), plain numbers only, 2 to 12 bars or 3 to 40 points. Only numbers a source states and that were measured the same way; name the sources in the text beside it. Never estimate a value to fill a chart, and leave the chart out when the numbers do not compare.\n";

const MAX_BARS: usize = 12;
const MAX_POINTS: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub title: String,
    pub line: bool,
    /// Label and value, in the order given.
    pub points: Vec<(String, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text(String),
    Chart(Chart),
}

/// `md` with the charts taken out of it. Text that holds none comes back as one block.
pub fn blocks(md: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut lines = md.lines();
    // Another fence may quote a chart: what is inside it is not one.
    let mut fence = None;
    while let Some(line) = lines.next() {
        let info = line.strip_prefix("```").map(|l| l.trim_start_matches('`').trim());
        if fence.is_none() && info.is_some_and(|i| i.eq_ignore_ascii_case("mermaid")) {
            let body: Vec<&str> = lines.by_ref().take_while(|l| !l.trim().starts_with("```")).collect();
            match parse(&body) {
                Some(chart) => {
                    push_text(&mut out, &mut text);
                    out.push(Block::Chart(chart));
                }
                None => text.push_str(&format!("{line}\n{}\n```\n", body.join("\n"))),
            }
            continue;
        }
        crate::research::fence_step(&mut fence, line);
        text.push_str(line);
        text.push('\n');
    }
    push_text(&mut out, &mut text);
    out
}

fn push_text(out: &mut Vec<Block>, text: &mut String) {
    if !text.trim().is_empty() {
        out.push(Block::Text(text.trim_matches('\n').to_string()));
    }
    text.clear();
}

fn parse(body: &[&str]) -> Option<Chart> {
    let mut lines = body.iter().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with("%%"));
    let head = lines.next()?;
    if !matches!(head.split_whitespace().next()?, "xychart-beta" | "xychart") {
        return None;
    }
    let (mut title, mut labels, mut values) = (String::new(), None, None);
    for l in lines {
        let (word, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        match word {
            "title" => title = unquote(rest),
            "x-axis" => labels = Some(list(rest)?),
            // The scale comes from the values.
            "y-axis" => {}
            "bar" | "line" if values.is_none() => {
                let v: Option<Vec<f64>> = list(rest)?.iter().map(|x| x.parse().ok()).collect();
                values = Some((word == "line", v?));
            }
            _ => return None,
        }
    }
    let (labels, (line, values)) = (labels?, values?);
    let fits = if line { (3..=MAX_POINTS).contains(&values.len()) } else { (2..=MAX_BARS).contains(&values.len()) };
    // Bars start at zero and grow one way.
    let sound = values.iter().all(|v| v.is_finite() && (line || *v >= 0.));
    (fits && sound && labels.len() == values.len())
        .then(|| Chart { title, line, points: labels.into_iter().zip(values).collect() })
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches('"').trim().to_string()
}

/// The items of `[a, "b, c", d]`. A comma inside quotes does not split.
fn list(s: &str) -> Option<Vec<String>> {
    let s = s.trim();
    let inner = s[s.find('[')?..].strip_prefix('[')?.strip_suffix(']')?;
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in inner.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            c => out.last_mut()?.push(c),
        }
    }
    let out: Vec<String> = out.iter().map(|x| x.trim().to_string()).collect();
    (!quoted && out.iter().all(|x| !x.is_empty())).then_some(out)
}

/// `1,234,567.5`: the number as given, with its thousands apart.
pub fn number(v: f64) -> String {
    let s = format!("{}", v.abs());
    let (int, frac) = s.split_once('.').map_or((s.as_str(), None), |(i, f)| (i, Some(f)));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        // Four digits stay together: they may be a year.
        if i > 0 && int.len() > 4 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    let sign = if v < 0. { "-" } else { "" };
    frac.map_or_else(|| format!("{sign}{out}"), |f| format!("{sign}{out}.{f}"))
}

/// An axis label: the scale puts its lines where they fit, so three digits say enough.
pub fn tick(v: f64) -> String {
    if v == 0. || !v.is_finite() {
        return "0".into();
    }
    let places = 2 - v.abs().log10().floor() as i32;
    let round = if places < 0 {
        let unit = 10f64.powi(-places);
        (v / unit).round() * unit
    } else {
        format!("{v:.*}", places as usize).parse().unwrap_or(v)
    };
    number(round)
}

impl Chart {
    pub fn max(&self) -> f64 {
        self.points.iter().map(|(_, v)| *v).fold(f64::MIN, f64::max)
    }

    /// Length of a bar next to the longest one, 0 to 1.
    pub fn share(&self, v: f64) -> f32 {
        let max = self.max();
        if max > 0. { (v / max) as f32 } else { 0. }
    }

    /// The whole chart in words, for a screen reader.
    pub fn spoken(&self) -> String {
        let list: Vec<String> = self.points.iter().map(|(l, v)| format!("{l}: {}", number(*v))).collect();
        let kind = if self.line { "Line chart" } else { "Bar chart" };
        format!("{kind}. {}. {}", self.title, list.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: &str = "```mermaid\nxychart-beta\n    title \"Rows per second\"\n    x-axis [\"SQLite, WAL\", redb]\n    y-axis \"rows\" 0 --> 9\n    bar [120000, 8.5]\n```";

    #[test]
    fn a_chart_is_cut_out_of_the_text_around_it() {
        let got = blocks(&format!("Before\n\n{BAR}\nAfter\n"));
        let chart = Chart {
            title: "Rows per second".into(),
            line: false,
            points: vec![("SQLite, WAL".into(), 120000.), ("redb".into(), 8.5)],
        };
        assert_eq!(got, [Block::Text("Before".into()), Block::Chart(chart.clone()), Block::Text("After".into())]);
        assert_eq!(chart.spoken(), "Bar chart. Rows per second. SQLite, WAL: 120,000; redb: 8.5");
        assert_eq!((chart.share(120000.), number(2026.), number(-1234567.25)), (1., "2026".into(), "-1,234,567.25".into()));
        assert_eq!([105.81395626, 14020.7, -0.0123456, 0., 7.].map(tick), ["106", "14,000", "-0.0123", "0", "7"]);
        // The example the Lead is given is one Mu can draw.
        assert!(blocks(CHART_RULE).iter().any(|b| matches!(b, Block::Chart(_))));
    }

    #[test]
    fn what_cannot_be_drawn_stays_in_the_text() {
        let text = |md: &str| {
            let got = blocks(md);
            assert_eq!(got, [Block::Text(md.trim_end().to_string())], "{md}");
        };
        text("```mermaid\ngraph TD\nA --> B\n```");
        text(&BAR.replace("8.5]", "-8.5]"));
        text(&BAR.replace("8.5]", "about 9]"));
        text(&BAR.replace("8.5]", "NaN]"));
        text(&BAR.replace(", redb", ""));
        text(&BAR.replace("8.5]", "8.5]\n    bar [1, 2]"));
        text(&BAR.replace("bar [", "line ["));
        text(&format!("````md\n{BAR}\n````"));
        text(&format!("~~~\n{BAR}\n~~~"));
        assert!(blocks("").is_empty());
    }
}
