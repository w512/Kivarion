//! The icon of a web site from icon.horse, which learns the domain and nothing
//! else, or from the site itself. Only on request, and only while the setting
//! is on.
use std::{
    collections::HashSet,
    io::Read as _,
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::{Duration, Instant},
};
use ureq::{
    ResponseExt as _,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

pub const LIMIT: u64 = 256 * 1024;
/// Of a page only this much is read.
const PAGE: u64 = 512 * 1024;

/// Some sites refuse a request without a name. This one says nothing of us.
const BROWSER: &str = "Mozilla/5.0";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    /// icon.horse
    Service,
    /// The site itself, which sees the address of this computer.
    Site,
}

/// Replaced in tests.
pub type Fetch = Arc<dyn Fn(&str, Source) -> Option<Vec<u8>> + Send + Sync>;

/// The domain of a web address. Names of a local network stay here.
pub fn domain(address: &str) -> Option<String> {
    let address = url::Url::parse(&crate::model::web(address)?).ok()?;
    let url::Host::Domain(name) = address.host()? else {
        return None;
    };
    let name = name.trim_end_matches('.');
    let (_, top) = name.rsplit_once('.')?;
    let local = [
        "local",
        "localhost",
        "internal",
        "lan",
        "home",
        "arpa",
        "test",
    ];
    (!local.contains(&top)).then(|| name.to_owned())
}

/// No address of a local network, wherever a name or a redirect leads.
#[derive(Debug, Default)]
struct Public(DefaultResolver);

impl Resolver for Public {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut allowed = self.empty();
        for address in self.0.resolve(uri, config, timeout)?.iter() {
            if public(address.ip()) {
                allowed.push(*address);
            }
        }
        if allowed.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(allowed)
    }
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && b & 0xc0 == 64)
                || (a, b, c) == (192, 0, 0)
                || (a == 198 && b & 0xfe == 18))
        }
        // Global addresses, without those that carry an IPv4 one (6to4,
        // Teredo) or belong to examples.
        IpAddr::V6(ip) => {
            let [a, b, .., c, d] = ip.segments();
            // NAT64: how an IPv4 address looks in a network without IPv4.
            if ip.segments()[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return public(Ipv4Addr::from_bits(u32::from(c) << 16 | u32::from(d)).into());
            }
            a & 0xe000 == 0x2000 && a != 0x2002 && !(a == 0x2001 && matches!(b, 0 | 0xdb8))
        }
    }
}

// Deprecated for the lack of post-quantum algorithms, which a request for the
// icon of a public site can do without.
#[allow(deprecated)]
fn agent(name: &str, resolver: impl Resolver) -> ureq::Agent {
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(ring);
    let config = ureq::Agent::config_builder()
        .tls_config(tls.build())
        .https_only(true)
        .max_redirects(5)
        .user_agent(name)
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), resolver)
}

/// Blocks for a few seconds at most.
pub fn fetch(domain: &str, source: Source) -> Option<Vec<u8>> {
    match source {
        Source::Service => {
            let agent = agent("", DefaultResolver::default());
            let until = Instant::now() + Duration::from_secs(8);
            let answer = get(&agent, &format!("https://icon.horse/icon/{domain}"), until)?;
            // A drawn letter in place of an icon; the entry shows its own.
            let drawn = answer.headers().get("x-icon-fallback");
            if drawn.is_some_and(|value| value == "true") {
                return None;
            }
            image(answer)
        }
        Source::Site => {
            let agent = agent(BROWSER, Public::default());
            let until = Instant::now() + Duration::from_secs(12);
            let bare = domain.strip_prefix("www.").filter(|d| d.contains('.'));
            let mut hosts = [Some(domain), bare].into_iter().flatten();
            hosts.find_map(|host| from_site(&agent, host, until))
        }
    }
}

/// Where this address leads, without going there.
pub fn redirect(address: &str) -> Option<String> {
    let request = agent("", DefaultResolver::default()).get(address).config();
    let request = request
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(Duration::from_secs(12)));
    let answer = request.build().call().ok()?;
    let to = answer.headers().get("location")?;
    to.to_str().ok().map(str::to_owned)
}

type Answer = ureq::http::Response<ureq::Body>;

fn get(agent: &ureq::Agent, address: &str, until: Instant) -> Option<Answer> {
    let left = until.checked_duration_since(Instant::now())?;
    let request = agent.get(address).config().timeout_global(Some(left));
    request.build().call().ok()
}

fn image(mut answer: Answer) -> Option<Vec<u8>> {
    let data = answer.body_mut().with_config().limit(LIMIT).read_to_vec();
    data.ok()
        .filter(|data| kivarion_core::image_type(data).is_some())
}

fn from_site(agent: &ureq::Agent, host: &str, until: Instant) -> Option<Vec<u8>> {
    let home = url::Url::parse(&format!("https://{host}/")).ok()?;
    let mut found = vec![];
    if let Some(mut page) = get(agent, home.as_str(), until) {
        // Where the redirects led.
        let base = url::Url::parse(&page.get_uri().to_string()).unwrap_or(home.clone());
        let mut html = vec![];
        let reader = page.body_mut().as_reader();
        // The links are at the beginning; what was read before an error counts.
        _ = reader.take(PAGE).read_to_end(&mut html);
        found = links(&String::from_utf8_lossy(&html), &base);
        found.truncate(4);
    }
    for path in ["/apple-touch-icon.png", "/favicon.ico"] {
        found.extend(home.join(path));
    }
    let mut seen = HashSet::new();
    found.retain(|link| seen.insert(link.clone()));
    found
        .iter()
        .find_map(|link| image(get(agent, link.as_str(), until)?))
}

/// The icons a page names, the largest first.
fn links(html: &str, base: &url::Url) -> Vec<url::Url> {
    // The same length, so positions fit both.
    let lower = html.to_ascii_lowercase();
    let mut found = vec![];
    for (at, tag) in lower.match_indices("<link") {
        let Some(tag) = attributes(&html[at + tag.len()..]) else {
            continue;
        };
        let value = |name: &str| tag.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        let rel = value("rel").unwrap_or_default().to_ascii_lowercase();
        let touch = rel
            .split_whitespace()
            .any(|r| r.starts_with("apple-touch-icon"));
        if !touch && !rel.split_whitespace().any(|r| r == "icon") {
            continue;
        }
        let Some(link) = value("href")
            .filter(|h| !h.trim().is_empty())
            .and_then(|h| base.join(&h.replace("&amp;", "&")).ok())
        else {
            continue;
        };
        if link.scheme() != "https" {
            continue;
        }
        let sizes = value("sizes").unwrap_or_default().to_ascii_lowercase();
        let size = sizes
            .split_whitespace()
            .filter_map(|size| size.split_once('x')?.0.parse::<u32>().ok())
            .max();
        let drawn = sizes == "any" || link.path().ends_with(".svg");
        let size = size.unwrap_or(if touch || drawn { 180 } else { 16 });
        found.push((size, link));
    }
    found.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    found.into_iter().map(|(_, link)| link).collect()
}

/// Names and values up to the end of a tag.
fn attributes(mut rest: &str) -> Option<Vec<(String, String)>> {
    if !rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '/') {
        return None;
    }
    let mut found = vec![];
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if rest.is_empty() || rest.starts_with('>') {
            return Some(found);
        }
        let ends = |c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/');
        // A stray "=" is taken for a name, so that every turn moves on.
        let mut later = rest.char_indices().skip(1);
        let end = later.find(|(_, c)| ends(*c)).map_or(rest.len(), |(i, _)| i);
        let name = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
            (value, rest) = match quote {
                Some(quote) => after[1..].split_once(quote)?,
                None => {
                    let end = after.find(|c: char| c.is_ascii_whitespace() || c == '>');
                    after.split_at(end.unwrap_or(after.len()))
                }
            };
        }
        found.push((name, value.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_public_domain_is_sent() {
        for (address, expected) in [
            (
                "https://user.Example.com:8443/a?token=1#b",
                Some("user.example.com"),
            ),
            ("example.com", Some("example.com")),
            (
                "https://b\u{fc}cher.example.",
                Some("xn--bcher-kva.example"),
            ),
            ("https://me:secret@example.com", None),
            ("http://192.168.0.1/admin", None),
            ("http://[::1]/", None),
            ("http://router/", None),
            ("http://nas.local", None),
            ("file:///etc/passwd", None),
            ("", None),
        ] {
            assert_eq!(super::domain(address).as_deref(), expected, "{address}");
        }
    }

    #[test]
    fn icons_are_found_in_a_page() {
        let base = url::Url::parse("https://example.com/en/").unwrap();
        let found = |html: &str| {
            let links = super::links(html, &base).into_iter();
            links.map(String::from).collect::<Vec<_>>()
        };
        let page = r#"<!doctype html><html><head>
            <LINK REL="shortcut icon" href=/favicon.ico>
            <link rel='icon' sizes="32x32 96x96" href='img/96.png?a=1&amp;b=2'/>
            <link href="//cdn.example.net/touch.png" rel="apple-touch-icon">
            <link rel="stylesheet" href="/style.css"><links rel="icon" href="/no.png">
            <link rel="mask-icon" href="/mask.svg"><link rel="icon">
            <link rel="icon" href="data:image/png;base64,AAAA">
            <link rel="icon" href="http://example.com/plain.png">"#;
        assert_eq!(
            found(page),
            [
                "https://cdn.example.net/touch.png",
                "https://example.com/en/img/96.png?a=1&b=2",
                "https://example.com/favicon.ico",
            ]
        );
        for broken in [
            "<link",
            "<link ",
            "<link rel",
            "<link rel=",
            "<link rel=\"icon",
            "<link = = \u{e9}=\u{e9} \u{e9}",
            "\u{130}<link rel=icon href",
        ] {
            assert!(found(broken).is_empty(), "{broken}");
        }
    }

    #[test]
    fn nothing_is_asked_in_a_local_network() {
        for (ip, expected) in [
            ("93.184.216.34", true),
            ("2606:4700::1111", true),
            ("127.0.0.1", false),
            ("10.1.2.3", false),
            ("172.16.0.1", false),
            ("192.168.1.1", false),
            ("169.254.169.254", false),
            ("100.64.0.1", false),
            ("0.0.0.0", false),
            ("255.255.255.255", false),
            ("::1", false),
            ("::ffff:192.168.1.1", false),
            ("64:ff9b::c0a8:101", false),
            ("64:ff9b::5db8:d822", true),
            ("2002:c0a8:101::", false),
            ("fe80::1", false),
            ("fd00::1", false),
        ] {
            assert_eq!(super::public(ip.parse().unwrap()), expected, "{ip}");
        }
        // The check is in the way of every connection, also after a redirect.
        for address in ["https://127.0.0.1:9/", "https://localhost:9/"] {
            let answer = super::agent("", super::Public::default())
                .get(address)
                .call();
            assert!(
                matches!(answer, Err(ureq::Error::HostNotFound)),
                "{address}"
            );
        }
    }

    #[test]
    #[ignore = "asks icon.horse and a site, run by hand"]
    fn a_real_icon_arrives() {
        for source in [super::Source::Service, super::Source::Site] {
            let icon = super::fetch("github.com", source).expect("an icon");
            assert!(crate::look::picture(icon).is_some());
            assert_eq!(super::fetch("no-such-site.example", source), None);
        }
    }
}
