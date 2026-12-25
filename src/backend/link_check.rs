//! Opens the links of a research report to see which ones exist. The links were written by a model
//! that had read arbitrary web pages, so nothing here may reach this machine or its network: every
//! hop's address is resolved and judged first, and curl is pinned to exactly that address.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;

use crate::model::{LinkCheck, LinkState};

/// Reports rarely cite more; the rest is listed as not checked.
const MAX_LINKS: usize = 60;
const AT_ONCE: usize = 8;
const MAX_HOPS: usize = 6;

enum Outcome {
    Status(u16),
    NoSuchHost,
    Refused(&'static str),
}

pub async fn check_links(urls: Vec<String>) -> Vec<LinkCheck> {
    let sem = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    let mut set = tokio::task::JoinSet::new();
    for (i, url) in urls.iter().take(MAX_LINKS).cloned().enumerate() {
        let sem = sem.clone();
        set.spawn(async move {
            let _permit = sem.acquire().await.ok();
            (i, visit(url).await)
        });
    }
    let mut got = HashMap::new();
    while let Some(done) = set.join_next().await {
        if let Ok((i, outcome)) = done {
            got.insert(i, outcome);
        }
    }
    // A name that does not resolve only counts against the link when this machine is online.
    let online = got.values().any(|o| matches!(o, Outcome::Status(s) if *s > 0));
    urls.into_iter()
        .enumerate()
        .map(|(i, url)| {
            let (state, note) = match got.get(&i) {
                Some(o) => judge(o, online),
                None => (LinkState::Unknown, "Not checked".into()),
            };
            LinkCheck { url, state, note }
        })
        .collect()
}

fn judge(o: &Outcome, online: bool) -> (LinkState, String) {
    match o {
        Outcome::Status(200..=299) => (LinkState::Opens, String::new()),
        Outcome::Status(404 | 410) => (LinkState::Missing, "Page not found".into()),
        Outcome::NoSuchHost if online => (LinkState::Missing, "Site not found".into()),
        Outcome::Status(0) | Outcome::NoSuchHost => (LinkState::Unknown, "No answer".into()),
        Outcome::Status(s) => (LinkState::Unknown, format!("Not checked, the site answered {s}")),
        Outcome::Refused(why) => (LinkState::Unknown, (*why).into()),
    }
}

async fn visit(mut url: String) -> Outcome {
    for _ in 0..MAX_HOPS {
        let Some((host, port)) = web_host(&url) else {
            return Outcome::Refused("Not checked, unusual address");
        };
        let lookup = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            tokio::net::lookup_host((host.as_str(), port)),
        );
        let addrs: Vec<IpAddr> = match lookup.await {
            Ok(Ok(a)) => a.map(|a| a.ip()).collect(),
            Ok(Err(_)) => return Outcome::NoSuchHost,
            Err(_) => return Outcome::Status(0),
        };
        if addrs.is_empty() {
            return Outcome::NoSuchHost;
        }
        if !addrs.iter().all(is_public) {
            return Outcome::Refused("Not checked, private address");
        }
        let ip = addrs.iter().find(|a| a.is_ipv4()).unwrap_or(&addrs[0]);
        let ip = if ip.is_ipv6() { format!("[{ip}]") } else { ip.to_string() };
        let mut cmd = crate::backend::build_cli_command("curl");
        // `-q` first: no user config. No proxy: it would resolve the name again by itself.
        cmd.args(["-q", "-sS", "-g", "--noproxy", "*", "--proto", "=http,https"])
            .args(["--connect-timeout", "8", "-m", "12", "--limit-rate", "1M"])
            .args(["-A", "Mozilla/5.0 (compatible; link check)", "-w", "%{http_code} %{redirect_url}"])
            .args(["-o", if cfg!(windows) { "NUL" } else { "/dev/null" }])
            .args(["--resolve", &format!("{host}:{port}:{ip}"), "--url", &url])
            .stdin(std::process::Stdio::null());
        let Ok(out) = cmd.output().await else {
            return Outcome::Refused("Not checked, curl is missing");
        };
        // A body cut off by the time limit still has its status.
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let (code, next) = text.trim_end().split_once(' ').unwrap_or((text.trim(), ""));
        let code: u16 = code.parse().unwrap_or(0);
        if !(300..400).contains(&code) || next.is_empty() {
            return Outcome::Status(code);
        }
        url = next.to_string();
    }
    Outcome::Refused("Not checked, too many redirects")
}

/// Host and port of a plain web address. Anything two URL parsers could read differently is refused,
/// because curl must connect to the very host that was judged.
fn web_host(url: &str) -> Option<(String, u16)> {
    if url.contains('\\') || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let default = match scheme {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, p.parse().ok()?),
        Some(_) => return None,
        None => (authority, default),
    };
    // curl reads `--resolve -host:…` as "forget this pin" and would look the name up by itself.
    let plain = !host.is_empty()
        && !host.starts_with('-')
        && host.len() < 254
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    // `2130706433` and `0x7f.1` are 127.0.0.1 to some parsers: a name must not end in a number.
    let last = host.trim_end_matches('.').rsplit('.').next().unwrap_or("");
    let named = last.starts_with(|c: char| c.is_ascii_alphabetic());
    (plain && port != 0 && (named || host.parse::<Ipv4Addr>().is_ok())).then(|| (host.to_string(), port))
}

fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 88 && c == 99)
                || (a == 198 && (18..20).contains(&b)))
        }
        IpAddr::V6(v6) => public_v6(v6),
    }
}

/// Global unicast only, without the ranges that wrap or tunnel to an IPv4 address.
fn public_v6(v6: &Ipv6Addr) -> bool {
    let s = v6.segments();
    (0x2000..0x4000).contains(&s[0]) && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_addresses_are_opened() {
        assert_eq!(web_host("https://docs.rs/x?y#z"), Some(("docs.rs".into(), 443)));
        assert_eq!(web_host("http://a.b:8080/x"), Some(("a.b".into(), 8080)));
        assert_eq!(web_host("http://1.1.1.1/"), Some(("1.1.1.1".into(), 80)));
        for bad in [
            "file:///etc/passwd", "ftp://a.b/", "http://user@a.b/", "http://a.b:80@c.d/", "http://a.b\\@c.d/",
            "http://2130706433/", "http://0x7f.1/", "http://127.1/", "http://[::1]/", "http://é.example/",
            "http://a.b:/", "http:///x", "http://a b/", "http://a.b:0/", "http://a.b:99999/", "http://-a.b/",
        ] {
            assert_eq!(web_host(bad), None, "{bad}");
        }
    }

    #[test]
    fn private_and_special_addresses_are_not_public() {
        for bad in [
            "127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0",
            "224.0.0.1", "255.255.255.255", "198.18.0.1", "::1", "::", "fe80::1", "fc00::1", "::ffff:127.0.0.1",
            "64:ff9b::7f00:1", "2002:7f00:1::", "2001:db8::1", "2001::1",
        ] {
            assert!(!is_public(&bad.parse().unwrap()), "{bad}");
        }
        for good in ["1.1.1.1", "140.82.112.3", "2606:4700::1111", "2001:4860:4860::8888"] {
            assert!(is_public(&good.parse().unwrap()), "{good}");
        }
    }

    #[test]
    fn a_name_that_does_not_resolve_is_only_missing_when_online() {
        assert_eq!(judge(&Outcome::NoSuchHost, true).0, LinkState::Missing);
        assert_eq!(judge(&Outcome::NoSuchHost, false).0, LinkState::Unknown);
        assert_eq!(judge(&Outcome::Status(404), true).0, LinkState::Missing);
        assert_eq!(judge(&Outcome::Status(403), true).0, LinkState::Unknown);
        assert_eq!(judge(&Outcome::Status(200), true).0, LinkState::Opens);
    }

    #[tokio::test]
    async fn local_links_are_never_requested() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let got = check_links(vec![format!("http://localhost:{port}/"), format!("http://127.0.0.1:{port}/")]).await;
        assert!(got.iter().all(|l| l.state == LinkState::Unknown), "{got:?}");
        let knock = tokio::time::timeout(std::time::Duration::from_millis(100), server.accept()).await;
        assert!(knock.is_err());
    }
}
