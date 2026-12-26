//! A finished report as a PDF: a self-contained web page, printed by the browser already on this
//! computer. Reports quote the web, so the page runs no script and loads nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::chart::{Block, Chart, blocks, number};

const CSS: &str = "@page{margin:18mm 17mm}*{box-sizing:border-box}\
body{font:11pt/1.55 'Segoe UI',system-ui,-apple-system,Helvetica,Arial,sans-serif;color:#1c1c1f;margin:0 auto;max-width:176mm;overflow-wrap:anywhere;print-color-adjust:exact;-webkit-print-color-adjust:exact}\
h1{font-size:20pt;line-height:1.25;margin:0 0 5mm}h2{font-size:14pt;margin:9mm 0 2mm}h3,h4{font-size:11.5pt;margin:6mm 0 1.5mm}\
h1,h2,h3,h4,figcaption{break-after:avoid}p,ul,ol,table,pre,figure{margin:0 0 3.5mm}li{margin-bottom:1mm}a{color:#1b5fae;text-decoration:underline;text-underline-offset:2px}\
table{border-collapse:collapse;width:100%;font-size:10pt}th,td{text-align:left;vertical-align:top;padding:1.6mm 2.4mm;border-bottom:1px solid #d6d6d9}th{font-weight:600}tr,figure,pre{break-inside:avoid}\
code{font:.92em Consolas,'JetBrains Mono',monospace}pre{background:#f4f4f5;padding:3mm;border-radius:4px;white-space:pre-wrap}\
blockquote{margin:0 0 3.5mm;padding:0 5mm;color:#4a4a50}figure{padding:2mm 0}figcaption{font-weight:600;font-size:10pt;margin-bottom:2mm}\
.b{display:grid;grid-template-columns:38mm 1fr;gap:1.4mm 3mm;align-items:center;font-size:9.5pt}.b div{display:flex;align-items:center;gap:2mm}.b i{display:block;height:4mm;background:#257de0;border-radius:0 3px 3px 0}\
svg{width:100%;height:auto;display:block}svg text{font-size:11px;fill:#55555c}";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The report as one web page. Raw HTML in it is shown as text.
pub fn page(title: &str, md: &str) -> String {
    // The text is read in one go, so a footnote or `[1]:` below a chart still counts above it. A word
    // no report can know holds each chart's place.
    let mark = format!("chart{}x", uuid::Uuid::new_v4().simple());
    let (mut text, mut charts) = (String::new(), Vec::new());
    for b in blocks(md) {
        match b {
            Block::Text(t) => {
                // Mu's own marks around the source check are not part of the text.
                for l in t.lines().filter(|l| !(l.starts_with("<!-- ") && l.contains("mu:source-check"))) {
                    text.push_str(l);
                    text.push('\n');
                }
            }
            Block::Chart(c) => {
                text.push_str(&format!("\n{mark}{}x\n\n", charts.len()));
                charts.push(figure(&c));
            }
        }
    }
    let html = markdown::to_html_with_options(&text, &markdown::Options::gfm());
    let mut body = without_local_links(&html.unwrap_or_else(|_| format!("<pre>{}</pre>", esc(&text))));
    for (i, chart) in charts.iter().enumerate() {
        body = body.replace(&format!("<p>{mark}{i}x</p>"), chart);
    }
    let title = if title.is_empty() { "Research report" } else { title };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
        <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
        <title>{}</title><style>{CSS}</style></head><body>{body}</body></html>",
        esc(title)
    )
}

/// A link to a file of the project works nowhere else, and would print this computer's folders.
fn without_local_links(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find("<a href=\"") {
        let (before, link) = rest.split_at(i + 9);
        let keep = ["http://", "https://", "mailto:", "#"].iter().any(|s| link.starts_with(s));
        if keep {
            out.push_str(before);
            rest = link;
        } else {
            out.push_str(&before[..i]);
            out.push_str("<a>");
            rest = link.find('>').map_or("", |e| &link[e + 1..]);
        }
    }
    out + rest
}

fn figure(c: &Chart) -> String {
    let body = if c.line { line_svg(c) } else { bars(c) };
    format!("<figure><figcaption>{}</figcaption>{body}</figure>", esc(&c.title))
}

fn bars(c: &Chart) -> String {
    let rows: String = c
        .points
        .iter()
        .map(|(l, v)| {
            format!(
                "<span>{}</span><div><i style=\"width:{:.1}%\"></i>{}</div>",
                esc(l),
                // Room for the number beside the longest bar.
                c.share(*v) * 80.,
                number(*v)
            )
        })
        .collect();
    format!("<div class=\"b\">{rows}</div>")
}

fn line_svg(c: &Chart) -> String {
    let (w, h, left, bottom, top) = (640., 220., 8., 24., 22.);
    let min = c.points.iter().map(|(_, v)| *v).fold(0., f64::min);
    let span = (c.max().max(0.) - min).max(f64::MIN_POSITIVE);
    let last = c.points.len().saturating_sub(1);
    let x = |i: usize| left + (w - 2. * left) * i as f64 / last.max(1) as f64;
    let y = |v: f64| top + (h - top - bottom) * (1. - (v - min) / span);
    let path: Vec<String> = c.points.iter().enumerate().map(|(i, (_, v))| format!("{:.1},{:.1}", x(i), y(*v))).collect();
    let anchor = |i: usize| if i == 0 { "start" } else if i == last { "end" } else { "middle" };
    // At most seven names fit under the line; every number would crowd it, so only its ends and peak.
    let step = c.points.len().div_ceil(7);
    let peak = c.points.iter().position(|(_, v)| *v == c.max()).unwrap_or(0);
    let mut marks = String::new();
    for (i, (l, v)) in c.points.iter().enumerate() {
        if i == last || (i % step == 0 && i + step <= last) {
            marks.push_str(&format!("<text x=\"{:.1}\" y=\"{}\" text-anchor=\"{}\">{}</text>", x(i), h - 6., anchor(i), esc(l)));
        }
        if i == 0 || i == last || i == peak {
            marks.push_str(&format!(
                "<circle cx=\"{0:.1}\" cy=\"{1:.1}\" r=\"4\" fill=\"#257de0\"/><text x=\"{0:.1}\" y=\"{2:.1}\" text-anchor=\"{3}\">{4}</text>",
                x(i), y(*v), y(*v) - 9., anchor(i), number(*v)
            ));
        }
    }
    format!(
        "<svg viewBox=\"0 0 {w} {h}\"><line x1=\"{left}\" x2=\"{}\" y1=\"{1:.1}\" y2=\"{1:.1}\" stroke=\"#c9c9cd\"/>\
        <polyline points=\"{2}\" fill=\"none\" stroke=\"#257de0\" stroke-width=\"2\" stroke-linejoin=\"round\"/>{marks}</svg>",
        w - left, y(0.), path.join(" ")
    )
}

/// Edge comes with Windows; Chrome and Chromium print the same way.
pub fn browser() -> Option<PathBuf> {
    #[cfg(windows)]
    for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        for exe in ["Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe", "Chromium/Application/chrome.exe"] {
            if let Some(p) = std::env::var_os(base).map(|b| Path::new(&b).join(exe)).filter(|p| p.is_file()) {
                return Some(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    for app in ["Google Chrome", "Microsoft Edge", "Chromium"] {
        let p = PathBuf::from(format!("/Applications/{app}.app/Contents/MacOS/{app}"));
        if p.is_file() {
            return Some(p);
        }
    }
    ["google-chrome", "chromium", "chromium-browser", "microsoft-edge"].iter().find_map(|n| which::which(n).ok())
}

/// Prints `page` to `to`, in place of an earlier PDF of the same report.
pub async fn save(page: String, to: PathBuf) -> Result<(), String> {
    let browser = browser().ok_or("Saving a PDF needs Edge or Chrome, and neither was found")?;
    let dir = std::env::temp_dir().join(format!("mu-pdf-{}", uuid::Uuid::new_v4()));
    let done = print(&browser, &dir, page, &to).await;
    // The browser's helpers may hold its profile a moment longer than the browser itself.
    for _ in 0..10 {
        if tokio::fs::remove_dir_all(&dir).await.is_ok() || !dir.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    done
}

async fn print(browser: &Path, dir: &Path, page: String, to: &Path) -> Result<(), String> {
    let broke = |e: std::io::Error| format!("The PDF could not be made: {e}");
    let (html, pdf) = (dir.join("report.html"), dir.join("report.pdf"));
    tokio::fs::create_dir_all(dir).await.map_err(broke)?;
    tokio::fs::write(&html, page).await.map_err(broke)?;
    let mut cmd = tokio::process::Command::new(browser);
    let arg = |name: &str, p: &Path| {
        let mut a = std::ffi::OsString::from(name);
        a.push(p);
        a
    };
    cmd.args(["--headless", "--disable-gpu", "--disable-extensions", "--no-first-run", "--no-pdf-header-footer"])
        // Its own profile, or the browser the user has open would take the job.
        .arg(arg("--user-data-dir=", &dir.join("profile")))
        .arg(arg("--print-to-pdf=", &pdf))
        .arg(&html)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(broke)?;
    match tokio::time::timeout(Duration::from_secs(60), child.wait()).await {
        Ok(r) => drop(r.map_err(broke)?),
        Err(_) => {
            let _ = child.kill().await;
            return Err("The browser took too long to make the PDF".into());
        }
    }
    let bytes = tokio::fs::read(&pdf).await.unwrap_or_default();
    if !bytes.starts_with(b"%PDF") {
        return Err("The browser did not make a PDF. Try again".into());
    }
    if let Some(parent) = to.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(broke)?;
    }
    tokio::fs::write(to, bytes)
        .await
        .map_err(|e| format!("The PDF could not be saved. If it is open in another app, close it and try again ({e})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MD: &str = "# T\n\nSee [docs](https://a.b/?x=1&y=2) and [code](src/a.rs:1) and [bad](javascript:alert(1)) and [later][1].\n\n<script>alert(1)</script>\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n```mermaid\nxychart-beta\ntitle \"A <b> chart\"\nx-axis [x, \"<i>\"]\nbar [2, 1]\n```\n\n```mermaid\nxychart-beta\nx-axis [1, 2, 3]\nline [2, 1, -1]\n```\n\n[1]: https://later.example\n\n<!-- mu:source-check -->\n## Source check\n\nAll links open.\n<!-- /mu:source-check -->\n";

    #[test]
    fn a_page_holds_the_report_and_nothing_that_runs_or_points_home() {
        let html = page("T & co", MD);
        for want in ["<title>T &amp; co</title>", "<table>", "href=\"https://a.b/?x=1&amp;y=2\"", "<a>code</a>",
            "&lt;script&gt;", "A &lt;b&gt; chart", "<span>&lt;i&gt;</span>", "width:80.0%", "width:40.0%", "<polyline", "Source check", "href=\"https://later.example\""] {
            assert!(html.contains(want), "{want} missing in {html}");
        }
        for never in ["<script", "javascript:", "src/a.rs", "mu:source-check", "NaN", "inf", "0x</p>"] {
            assert!(!html.contains(never), "{never} in {html}");
        }
    }
}
