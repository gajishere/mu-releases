//! Maps of how something works or is planned: a few numbered steps and what leads to what. An agent
//! writes one as a fenced `mu_map` block; anything this cannot read stays a code block.

use serde::Deserialize;

pub const LANG: &str = "mu_map";

/// How the Lead writes one. Part of the preamble of a project session.
pub const MAP_RULE: &str = "[MAPS]\n\
Draw a map in your answer when the user asks how something in this project works and it runs through three or more places in the code (open with it, then explain in short prose), and when you lay out a plan, workflow, process or architecture of three or more connected steps. Never draw a diagram with text characters, arrows or Mermaid in an answer; folder listings are fine. Mu draws the map as boxes from one fenced block:\n\
```mu_map\n\
{\"title\":\"How a refund works\",\"steps\":[\n\
{\"name\":\"POST /api/refunds\",\"kind\":\"route\",\"at\":\"src/routes/refunds.ts:12\",\"does\":\"Support opens the refund and says how much to give back.\",\"to\":[2]},\n\
{\"name\":\"refunds\",\"kind\":\"table\",\"at\":\"db/schema.sql:40\",\"does\":\"The refund is written down.\"}\n\
]}\n\
```\n\
3 to 12 steps, counted from 1; `to` lists where a step leads. `kind`: route, screen, function, class, table, job or external. Leave it out for a step that is none of these. `at`: `path:line` from the project root of code you have read, left out for anything else. `name`: at most 30 characters. `does`: one sentence, at most 90 characters. For existing code, draw only links you saw. No map for edits, a single function, a plain list, or a short answer.\n\n";

/// The same for a chat, which has no code to point at. Part of its system prompt.
pub const CHAT_MAP_RULE: &str = "When you lay out a plan, workflow, process or system of three or more connected steps, draw it as a map. Never draw a diagram with text characters, arrows or Mermaid. The app draws the map as boxes from one fenced block:\n\
```mu_map\n\
{\"title\":\"Choosing a design\",\"steps\":[\n\
{\"name\":\"Brief\",\"does\":\"What the page is for and who reads it.\",\"to\":[2,3]},\n\
{\"name\":\"Draft A\",\"does\":\"The safe direction.\",\"to\":[4]},\n\
{\"name\":\"Draft B\",\"does\":\"The bold direction.\",\"to\":[4]},\n\
{\"name\":\"Pick one\",\"does\":\"Someone who made neither compares them.\"}\n\
]}\n\
```\n\
3 to 12 steps, counted from 1; `to` lists where a step leads. `name`: at most 30 characters. `does`: one sentence, at most 90 characters. No map for a plain list or a short answer.";

const MAX_STEPS: usize = 24;
/// Longest name drawn in a box; the list under the diagram has all of it.
const NAME_CHARS: usize = 30;

pub const NODE_H: f32 = 32.0;
const ROW_GAP: f32 = 30.0;
const COL_GAP: f32 = 22.0;
/// Room a line takes where it passes between the boxes of a row.
const PASS_W: f32 = 10.0;
/// Distance between the lines that lead back up, right of everything else, and the room one needs
/// above the first row or below the last.
const BACK_GAP: f32 = 18.0;
/// A row wider than this goes on in the next one: about what a card shows at three quarters size.
const ROW_MAX_W: f32 = 900.0;
/// How far from the middle of a box a line that leads back leaves and arrives.
const BACK_SHIFT: f32 = 14.0;
/// Number, dot and padding of a box, and the width of one letter of its name.
const NODE_CHROME: f32 = 64.0;
const CHAR_W: f32 = 7.5;
pub const NAME_SIZE: f32 = 12.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Route,
    Screen,
    Function,
    Class,
    Table,
    Job,
    External,
    #[default]
    #[serde(other)]
    Other,
}

impl Kind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Route => "route",
            Self::Screen => "screen",
            Self::Function => "function",
            Self::Class => "class",
            Self::Table => "table",
            Self::Job => "job",
            Self::External => "external",
            Self::Other => "step",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Step {
    pub name: String,
    #[serde(default)]
    pub kind: Kind,
    /// `path:line` in the project.
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub does: String,
    /// Positions in `CodeMap::steps`, from 0 once parsed.
    #[serde(default)]
    pub to: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CodeMap {
    #[serde(default)]
    pub title: String,
    pub steps: Vec<Step>,
}

pub fn parse(code: &str) -> Option<CodeMap> {
    let mut map: CodeMap = serde_json::from_str(code).ok()?;
    let n = map.steps.len();
    if !(2..=MAX_STEPS).contains(&n) {
        return None;
    }
    for (i, s) in map.steps.iter_mut().enumerate() {
        // One line each, whatever the reply holds.
        for text in [&mut s.name, &mut s.does] {
            *text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        if s.name.is_empty() {
            return None;
        }
        s.at = s.at.take().map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
        let mut to: Vec<usize> =
            s.to.iter().filter_map(|t| t.checked_sub(1)).filter(|t| *t < n && *t != i).collect();
        to.sort_unstable();
        to.dedup();
        s.to = to;
    }
    map.title = map.title.split_whitespace().collect::<Vec<_>>().join(" ");
    if map.title.is_empty() {
        map.title = "Map".into();
    }
    Some(map)
}

/// The name as drawn in a box.
pub fn short_name(name: &str) -> String {
    if name.chars().count() <= NAME_CHARS {
        return name.to_string();
    }
    name.chars().take(NAME_CHARS - 1).chain(['…']).collect()
}

impl CodeMap {
    /// "6 steps, 1 table"
    pub fn summary(&self) -> String {
        let tables = self.steps.iter().filter(|s| s.kind == Kind::Table).count();
        let steps = format!("{} steps", self.steps.len());
        match tables {
            0 => steps,
            1 => format!("{steps}, 1 table"),
            n => format!("{steps}, {n} tables"),
        }
    }

    /// The map as a Markdown list, for places that cannot draw it.
    fn as_list(&self) -> String {
        let mut out = format!("**{}**\n\n", self.title);
        for (i, s) in self.steps.iter().enumerate() {
            out.push_str(&format!("{}. `{}`", i + 1, s.name.replace('`', "'")));
            if !s.does.is_empty() {
                out.push_str(&format!(": {}", s.does));
            }
            if !s.to.is_empty() {
                let to: Vec<String> = s.to.iter().map(|t| (t + 1).to_string()).collect();
                out.push_str(&format!(" → {}", to.join(", ")));
            }
            out.push('\n');
        }
        out
    }

    pub fn layout(&self) -> Layout {
        Layout::of(self)
    }
}

/// `md` with its maps written out as lists.
pub fn maps_as_lists(md: &str) -> std::borrow::Cow<'_, str> {
    const OPEN: &str = "```mu_map";
    if !md.contains(OPEN) {
        return md.into();
    }
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(at) = rest.find(OPEN) {
        let body = &rest[at + OPEN.len()..];
        let Some(end) = body.find("\n```") else { break };
        out.push_str(&rest[..at]);
        match parse(&body[..end]) {
            Some(map) => out.push_str(map.as_list().trim_end()),
            None => out.push_str(&rest[at..at + OPEN.len() + end + 4]),
        }
        rest = &body[end + 4..];
    }
    out.push_str(rest);
    out.into()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// Where the line goes, top to bottom; each piece leaves and arrives vertically. A line that
    /// leads back up is the corners it turns instead: below its box, up its lane right of
    /// everything, and down into the other box.
    pub points: Vec<(f32, f32)>,
    pub back: bool,
}

/// Where everything is drawn, in pixels at full size from the top left.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
    /// Left edge, top edge and width of each step's box.
    pub nodes: Vec<(f32, f32, f32)>,
    pub edges: Vec<Edge>,
}

/// What fills a place in a row: a step, or line number `n` passing through.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Step(usize),
    Pass(usize),
}

impl Layout {
    fn of(map: &CodeMap) -> Self {
        let n = map.steps.len();
        let width = |s: &Slot| match s {
            Slot::Step(i) => NODE_CHROME + CHAR_W * short_name(&map.steps[*i].name).chars().count() as f32,
            Slot::Pass(_) => PASS_W,
        };
        let back = back_edges(map);
        let is_back = |a: usize, b: usize| back.contains(&(a, b));

        // Row of each step: one below the lowest step that leads to it. Without the lines that
        // lead back there is no cycle, so `n` rounds settle it.
        let mut row = vec![0usize; n];
        for _ in 0..n {
            for (a, s) in map.steps.iter().enumerate() {
                for &b in s.to.iter().filter(|b| !is_back(a, **b)) {
                    row[b] = row[b].max(row[a] + 1);
                }
            }
        }

        // A step that leads to many others would make one very wide row.
        let mut r = 0;
        while r <= *row.iter().max().unwrap_or(&0) {
            let mut used = 0.0;
            let over: Vec<usize> = (0..n)
                .filter(|i| row[*i] == r)
                .filter(|i| {
                    used += width(&Slot::Step(*i)) + COL_GAP;
                    used > ROW_MAX_W
                })
                .collect();
            if !over.is_empty() {
                for (i, at) in row.iter_mut().enumerate() {
                    *at += usize::from(*at > r || over.contains(&i));
                }
            }
            r += 1;
        }

        let mut rows: Vec<Vec<Slot>> = vec![Vec::new(); row.iter().max().map_or(0, |m| m + 1)];
        for (i, r) in row.iter().enumerate() {
            rows[*r].push(Slot::Step(i));
        }
        // Each downward line as the slots it goes through, a pass in every row it skips.
        let mut lines: Vec<(usize, usize)> = Vec::new();
        for (a, s) in map.steps.iter().enumerate() {
            for &b in s.to.iter().filter(|b| !is_back(a, **b)) {
                for r in &mut rows[row[a] + 1..row[b]] {
                    r.push(Slot::Pass(lines.len()));
                }
                lines.push((a, b));
            }
        }
        let slot_at = |line: usize, r: usize| {
            let (a, b) = lines[line];
            if r == row[a] {
                Slot::Step(a)
            } else if r == row[b] {
                Slot::Step(b)
            } else {
                Slot::Pass(line)
            }
        };

        // Order each row by where its neighbours in the row before are, down and up a few times,
        // which untangles most crossings.
        for sweep in 0..6 {
            let down = sweep % 2 == 0;
            let order: Vec<usize> = if down { (1..rows.len()).collect() } else { (0..rows.len() - 1).rev().collect() };
            for r in order {
                let near = if down { r - 1 } else { r + 1 };
                let place = |s: Slot| rows[near].iter().position(|x| *x == s);
                let mut keyed: Vec<(f32, Slot)> = rows[r]
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let next: Vec<f32> = (0..lines.len())
                            .filter(|l| {
                                let (a, b) = lines[*l];
                                (row[a]..=row[b]).contains(&r)
                                    && (row[a]..=row[b]).contains(&near)
                                    && slot_at(*l, r) == *s
                            })
                            .filter_map(|l| place(slot_at(l, near)))
                            .map(|x| (x as f32 + 0.5) / rows[near].len() as f32)
                            .collect();
                        let own = (i as f32 + 0.5) / rows[r].len() as f32;
                        let key = if next.is_empty() { own } else { next.iter().sum::<f32>() / next.len() as f32 };
                        (key, *s)
                    })
                    .collect();
                keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
                rows[r] = keyed.into_iter().map(|(_, s)| s).collect();
            }
        }

        let row_w = |r: &Vec<Slot>| r.iter().map(width).sum::<f32>() + COL_GAP * (r.len() - 1) as f32;
        let inner = rows.iter().map(row_w).fold(0.0, f32::max);
        let above = if back.iter().any(|(_, b)| row[*b] == 0) { BACK_GAP } else { 0.0 };
        let below = if back.iter().any(|(a, _)| row[*a] == rows.len() - 1) { BACK_GAP } else { 0.0 };
        let top = |r: usize| above + r as f32 * (NODE_H + ROW_GAP);
        let mut nodes = vec![(0.0, 0.0, 0.0); n];
        let mut pass_x = vec![Vec::new(); lines.len()];
        for (r, slots) in rows.iter().enumerate() {
            let mut x = (inner - row_w(slots)) / 2.0;
            for s in slots {
                let w = width(s);
                match s {
                    Slot::Step(i) => nodes[*i] = (x, top(r), w),
                    // Rows are walked top to bottom, so each line's passes come in order.
                    Slot::Pass(l) => pass_x[*l].push((x + w / 2.0, top(r))),
                }
                x += w + COL_GAP;
            }
        }

        let mid = |i: usize| nodes[i].0 + nodes[i].2 / 2.0;
        let mut edges: Vec<Edge> = lines
            .iter()
            .zip(&pass_x)
            .map(|(&(from, to), passes)| {
                let mut points = vec![(mid(from), nodes[from].1 + NODE_H)];
                points.extend(passes.iter().flat_map(|&(x, y)| [(x, y), (x, y + NODE_H)]));
                points.push((mid(to), nodes[to].1));
                Edge { from, to, points, back: false }
            })
            .collect();
        for (i, &(from, to)) in back.iter().enumerate() {
            let lane = inner + BACK_GAP * (i + 1) as f32;
            // Lines side by side in a gap stay apart.
            let gap = 8.0 + 3.0 * (i % 4) as f32;
            let (out_x, in_x) = (mid(from) + BACK_SHIFT, mid(to) + BACK_SHIFT);
            let (out_y, in_y) = (nodes[from].1 + NODE_H, nodes[to].1);
            let points = vec![
                (out_x, out_y),
                (out_x, out_y + gap),
                (lane, out_y + gap),
                (lane, in_y - gap),
                (in_x, in_y - gap),
                (in_x, in_y),
            ];
            edges.push(Edge { from, to, points, back: true });
        }
        let w = inner + BACK_GAP * back.len() as f32;
        Self { w, h: top(rows.len() - 1) + NODE_H + below, nodes, edges }
    }
}

/// Lines that close a loop, found walking the steps in the order written.
fn back_edges(map: &CodeMap) -> Vec<(usize, usize)> {
    fn walk(map: &CodeMap, i: usize, state: &mut [u8], out: &mut Vec<(usize, usize)>) {
        state[i] = 1;
        for &t in &map.steps[i].to {
            match state[t] {
                0 => walk(map, t, state, out),
                1 => out.push((i, t)),
                _ => {}
            }
        }
        state[i] = 2;
    }
    let mut state = vec![0; map.steps.len()];
    let mut out = Vec::new();
    for i in 0..map.steps.len() {
        if state[i] == 0 {
            walk(map, i, &mut state, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(links: &[&[usize]]) -> CodeMap {
        let steps: Vec<_> = links
            .iter()
            .enumerate()
            .map(|(i, to)| serde_json::json!({"name": format!("step{i}"), "to": to}))
            .collect();
        parse(&serde_json::json!({"title": "T", "steps": steps}).to_string()).unwrap()
    }

    /// Every box is inside the drawing and none overlap; every line down goes down.
    fn sound(l: &Layout) {
        for (i, a) in l.nodes.iter().enumerate() {
            assert!(a.0 >= -0.1 && a.0 + a.2 <= l.w + 0.1 && a.1 >= 0.0 && a.1 + NODE_H <= l.h + 0.1, "{a:?} in {l:?}");
            for b in &l.nodes[i + 1..] {
                assert!(a.1 != b.1 || a.0 + a.2 < b.0 || b.0 + b.2 < a.0, "{a:?} on {b:?}");
            }
        }
        for e in l.edges.iter().filter(|e| !e.back) {
            assert!(e.points.windows(2).all(|p| p[0].1 < p[1].1), "{e:?}");
            // Where it passes a row it stays clear of the boxes.
            for p in &e.points[1..e.points.len() - 1] {
                assert!(l.nodes.iter().all(|n| p.1 < n.1 || p.1 > n.1 + NODE_H || p.0 < n.0 || p.0 > n.0 + n.2), "{e:?}");
            }
        }
    }

    #[test]
    fn the_example_in_the_rule_is_a_map() {
        let code = MAP_RULE.split("```mu_map\n").nth(1).unwrap().split("\n```").next().unwrap();
        let m = parse(code).unwrap();
        assert_eq!((m.title.as_str(), m.summary().as_str()), ("How a refund works", "2 steps, 1 table"));
        assert_eq!((m.steps[0].kind, &m.steps[0].to), (Kind::Route, &vec![1]));
        assert_eq!(m.steps[1].at.as_deref(), Some("db/schema.sql:40"));
    }

    #[test]
    fn the_example_for_a_chat_is_a_map_without_code() {
        let code = CHAT_MAP_RULE.split("```mu_map\n").nth(1).unwrap().split("\n```").next().unwrap();
        let m = parse(code).unwrap();
        assert_eq!((m.steps.len(), &m.steps[0].to), (4, &vec![1, 2]));
        assert!(m.steps.iter().all(|s| s.at.is_none() && s.kind == Kind::Other));
        sound(&m.layout());
        for tools in [true, false] {
            assert!(crate::chat::system_prompt(tools).contains(CHAT_MAP_RULE));
        }
    }

    #[test]
    fn bad_maps_are_refused_and_bad_links_dropped() {
        for bad in ["", "{", "[]", r#"{"steps":[{"name":"a"}]}"#, r#"{"steps":[{"name":"a"},{"name":" "}]}"#] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        let many: Vec<_> = (0..25).map(|i| serde_json::json!({"name": i.to_string()})).collect();
        assert_eq!(parse(&serde_json::json!({"steps": many}).to_string()), None);
        let m = parse(r#"{"steps":[{"name":"a\n b","kind":"wizard","at":" ","to":[0,1,2,2,9]},{"name":"b"}]}"#).unwrap();
        assert_eq!((m.steps[0].name.as_str(), m.steps[0].kind, &m.steps[0].at), ("a b", Kind::Other, &None));
        assert_eq!((m.steps[0].to.as_slice(), m.title.as_str()), (&[1][..], "Map"));
    }

    #[test]
    fn a_chain_that_fans_out_is_centred() {
        // The picture this came from: 1 > 2 > 3 > 4, 5, 6.
        let l = map(&[&[2], &[3], &[4, 5, 6], &[], &[], &[]]).layout();
        sound(&l);
        let mid = |i: usize| l.nodes[i].0 + l.nodes[i].2 / 2.0;
        assert!((mid(0) - mid(1)).abs() < 0.1 && (mid(2) - mid(4)).abs() < 0.1);
        assert!(l.nodes[3].0 < l.nodes[4].0 && l.nodes[4].0 < l.nodes[5].0);
        assert_eq!(l.edges.len(), 5);
    }

    #[test]
    fn long_lines_pass_between_boxes_and_loops_go_round() {
        let l = map(&[&[2, 4], &[3, 5], &[4], &[1], &[]]).layout();
        sound(&l);
        let long = l.edges.iter().find(|e| (e.from, e.to) == (0, 3)).unwrap();
        assert_eq!((long.points.len(), long.back), (6, false));
        let back = l.edges.iter().find(|e| e.back).unwrap();
        assert_eq!((back.from, back.to), (3, 0));
        assert!(l.nodes.iter().all(|n| n.0 + n.2 < back.points[2].0));
        assert!(back.points.iter().all(|p| (0.0..=l.w).contains(&p.0) && (0.0..=l.h).contains(&p.1)), "{back:?}");
        // Untangled: 1 leads to 4 and 2 leads to 3, listed the other way round.
        let l = map(&[&[4], &[3], &[], &[]]).layout();
        sound(&l);
        assert_eq!(l.nodes[0].0 < l.nodes[1].0, l.nodes[3].0 < l.nodes[2].0);
        // Ten branches of one step take two rows, not one of 1,300 pixels.
        let l = map(&[&[2, 3, 4, 5, 6, 7, 8, 9, 10, 11], &[12], &[], &[], &[], &[], &[], &[], &[], &[], &[12], &[]]).layout();
        sound(&l);
        assert!(l.w < 1000.0 && l.h > 3.0 * (NODE_H + ROW_GAP), "{} x {}", l.w, l.h);
        // Everything leads everywhere, at the largest size.
        let all: Vec<usize> = (1..=MAX_STEPS).collect();
        sound(&map(&vec![all.as_slice(); MAX_STEPS]).layout());
        sound(&map(&[&[], &[]]).layout());
    }

    #[test]
    fn a_map_becomes_a_list_where_it_cannot_be_drawn() {
        let md = "Hi\n```mu_map\n{\"title\":\"T\",\"steps\":[{\"name\":\"a\",\"does\":\"First.\",\"to\":[2]},{\"name\":\"b\"}]}\n```\nBye";
        assert_eq!(maps_as_lists(md), "Hi\n**T**\n\n1. `a`: First. → 2\n2. `b`\nBye");
        for same in ["plain", "```mu_map\n{", "```mu_map\nnope\n```\nx"] {
            assert_eq!(maps_as_lists(same), same);
        }
    }
}
