//! The icon of a web site from icon.horse, which learns the domain and nothing
//! else. Only on request, and only while the setting is on.
use std::{sync::Arc, time::Duration};

pub const LIMIT: u64 = 256 * 1024;

/// Replaced in tests.
pub type Fetch = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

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

/// Blocks for a few seconds at most.
// Deprecated for the lack of post-quantum algorithms, which a request for the
// icon of a public site can do without.
#[allow(deprecated)]
pub fn fetch(domain: &str) -> Option<Vec<u8>> {
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(ring);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls.build())
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(8)))
        .user_agent("")
        .build()
        .into();
    let answer = agent
        .get(format!("https://icon.horse/icon/{domain}"))
        .call();
    let mut answer = answer.ok()?;
    // A drawn letter in place of an icon; the entry shows its own.
    let drawn = answer.headers().get("x-icon-fallback");
    if drawn.is_some_and(|value| value == "true") {
        return None;
    }
    let data = answer.body_mut().with_config().limit(LIMIT).read_to_vec();
    data.ok().filter(|data| !data.is_empty())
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
    #[ignore = "asks icon.horse, run by hand"]
    fn a_real_icon_arrives() {
        let icon = super::fetch("github.com").expect("an icon");
        assert!(crate::look::picture(icon).is_some());
        assert_eq!(super::fetch("no-such-site.example"), None);
    }
}
