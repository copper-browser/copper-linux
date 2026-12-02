//! Links copied without the trackers riding on them (Mac
//! `Fork/CleanLinks.swift`, copper-browser/Copper#215).
//!
//! A copied address loses the parameters that only follow you around —
//! `utm_*`, `fbclid`, `gclid` and their kin, and a few that mean tracking
//! only on one site (YouTube's and Spotify's `si`) — and keeps every other
//! one, in the order and spelling it had, so the page still opens as it
//! was. Used by Copy Address, the page's Copy Link, Copy as Markdown and
//! Copy Link to Highlight.

use url::Url;

/// Dropped on every site: click ids and campaign tags no page needs to show itself.
pub const EVERYWHERE: &[&str] = &[
    "fbclid",
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "gad_source",
    "gad_campaignid",
    "srsltid",
    "_ga",
    "_gl",
    "msclkid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "yclid",
    "ysclid",
    "rdt_cid",
    "epik",
    "igshid",
    "ref_src",
    "mc_cid",
    "mc_eid",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "__hsfp",
    "hsctatracking",
    "mkt_tok",
    "oly_anon_id",
    "oly_enc_id",
    "_openstat",
    "vero_id",
    "vero_conv",
    "wickedid",
    "rb_clickid",
    "s_cid",
    "irclickid",
    "cjevent",
    "sscid",
    "elqtrackid",
    "elqtrack",
    "trk_contact",
    "trk_msg",
    "trk_module",
    "trk_sid",
];

/// Whole families: `utm_source`, `mtm_campaign`, `pk_kwd`, `hsa_acc`…
pub const PREFIXES: &[&str] = &["utm_", "mtm_", "pk_", "hsa_"];

/// Tracking on these sites (and their subdomains) only: elsewhere the same
/// name can be what the page needs (`si`, `s`, `ref`, `source`).
/// Hosts, names, name prefixes.
pub const SITES: &[(&[&str], &[&str], &[&str])] = &[
    (&["youtube.com", "youtu.be"], &["si", "pp", "feature"], &[]),
    (&["open.spotify.com"], &["si", "nd", "context"], &[]),
    (&["instagram.com"], &["igsh", "img_index"], &[]),
    (&["x.com", "twitter.com"], &["s", "t", "ref_url"], &[]),
    (&["threads.net", "threads.com"], &["xmt", "slof"], &[]),
    (
        &["tiktok.com"],
        &[
            "is_from_webapp",
            "sender_device",
            "sender_web_id",
            "_r",
            "_t",
        ],
        &[],
    ),
    (
        &["linkedin.com"],
        &[
            "trk",
            "trackingid",
            "lipi",
            "midtoken",
            "midsig",
            "trkemail",
        ],
        &[],
    ),
    (
        &["reddit.com"],
        &["share_id", "ref_source", "ref_campaign"],
        &[],
    ),
    (&["medium.com"], &["source"], &[]),
    (&["facebook.com"], &["mibextid", "sfnsn", "rdid"], &[]),
    (
        &[
            "amazon.com",
            "amazon.co.uk",
            "amazon.de",
            "amazon.fr",
            "amazon.it",
            "amazon.es",
            "amazon.ca",
            "amazon.co.jp",
            "amazon.in",
            "amazon.com.au",
        ],
        &[
            "ref",
            "ref_",
            "tag",
            "_encoding",
            "linkcode",
            "linkid",
            "camp",
            "creative",
            "creativeasin",
            "content-id",
            "crid",
            "sprefix",
            "qid",
            "sr",
            "dib",
            "dib_tag",
        ],
        &["pd_rd_", "pf_rd_"],
    ),
];

/// Whether `name` (already lowercased) only tracks, on `host`.
pub fn tracks(name: &str, host: &str) -> bool {
    if EVERYWHERE.contains(&name) || PREFIXES.iter().any(|p| name.starts_with(p)) {
        return true;
    }
    let host = host.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    SITES.iter().any(|(hosts, names, prefixes)| {
        hosts
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
            && (names.contains(&name) || prefixes.iter().any(|p| name.starts_with(p)))
    })
}

/// The address without its trackers; anything that isn't http(s), or has
/// none, comes back as it was. Only the query changes (the fragment stays,
/// even one with `?utm_` in it), and only when a tracker was in it.
pub fn strip(text: &str) -> String {
    let Ok(url) = Url::parse(text) else {
        return text.to_string();
    };
    let Some(host) = url
        .host_str()
        .filter(|_| matches!(url.scheme(), "http" | "https"))
    else {
        return text.to_string();
    };
    let hash = text.find('#').unwrap_or(text.len());
    let Some(mark) = text[..hash].find('?') else {
        return text.to_string();
    };
    let pairs: Vec<&str> = text[mark + 1..hash].split('&').collect();
    let tracker = |pair: &str| {
        let raw = pair.split('=').next().unwrap_or_default();
        let name = url::form_urlencoded::parse(raw.as_bytes())
            .next()
            .map(|(k, _)| k.to_lowercase())
            .unwrap_or_default();
        !name.is_empty() && tracks(&name, host)
    };
    if !pairs.iter().any(|p| tracker(p)) {
        return text.to_string();
    }
    let query: Vec<&str> = pairs
        .into_iter()
        .filter(|p| !p.is_empty() && !tracker(p))
        .collect();
    let query = if query.is_empty() {
        String::new()
    } else {
        format!("?{}", query.join("&"))
    };
    format!("{}{query}{}", &text[..mark], &text[hash..])
}

fn is_newline(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// `[title](address)`, the address cleaned. The label stays on one line and
/// its brackets are escaped; the address's parentheses and angle brackets
/// are percent-encoded, so every Markdown reader ends the link where it
/// ends (a Wikipedia `…_(film)` included).
pub fn markdown(title: &str, url: &str) -> String {
    let address = strip(url);
    let line = title
        .split(is_newline)
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut label = String::new();
    for c in if line.is_empty() { &address } else { &line }.chars() {
        if matches!(c, '\\' | '[' | ']') {
            label.push('\\');
        }
        label.push(c);
    }
    let destination = address
        .replace('(', "%28")
        .replace(')', "%29")
        .replace('<', "%3C")
        .replace('>', "%3E");
    format!("[{label}]({destination})")
}

/// The address with a text fragment (`#:~:text=`) that scrolls to and marks
/// `quote` when it opens. A short quote on one line goes in whole; a longer
/// one, or one across paragraphs (a match can't cross a block), as its
/// first and last few words (`text=start,end`). `None` without words.
pub fn highlight(url: &str, quote: &str) -> Option<String> {
    let lines: Vec<String> = quote
        .split(is_newline)
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    let (first, last) = (lines.first()?, lines.last()?);
    let words = |line: &str| -> Vec<String> { line.split(' ').map(str::to_string).collect() };
    let directive = if lines.len() == 1 && (first.chars().count() <= 300 || words(first).len() < 10)
    {
        fragment(first)
    } else {
        let start = words(first)
            .into_iter()
            .take(5)
            .collect::<Vec<_>>()
            .join(" ");
        let end_words = words(last);
        let end = end_words[end_words.len().saturating_sub(5)..].join(" ");
        format!("{},{}", fragment(&start), fragment(&end))
    };
    // An older directive goes; the page's own fragment (`#section`) stays in front.
    let text = strip(url);
    let (base, own) = match text.split_once('#') {
        Some((base, own)) => (base, own.split(":~:").next().unwrap_or_default()),
        None => (text.as_str(), ""),
    };
    Some(format!("{base}#{own}:~:text={directive}"))
}

/// Percent-encoded for a text directive: only ASCII letters, digits and
/// `._~` stay, so its own `-`, `,` and `&` can't be misread.
fn fragment(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trackers_go() {
        for (dirty, clean) in [
            (
                "https://example.com/post?utm_source=newsletter&utm_medium=email&utm_campaign=fall",
                "https://example.com/post",
            ),
            (
                "https://example.com/?fbclid=IwAR0abc",
                "https://example.com/",
            ),
            (
                "https://shop.example/item?id=42&gclid=Cj0KCQ&color=red",
                "https://shop.example/item?id=42&color=red",
            ),
            (
                "https://news.example/a?mc_eid=123&mc_cid=456&page=2",
                "https://news.example/a?page=2",
            ),
            (
                "https://x.example/?_hsenc=p2A&_hsmi=1&msclkid=9&dclid=3",
                "https://x.example/",
            ),
            (
                "https://example.com/?UTM_Source=caps",
                "https://example.com/",
            ),
            (
                "https://example.com/a?q=a%20b&utm_source=x#section-2",
                "https://example.com/a?q=a%20b#section-2",
            ),
            (
                "https://example.com/?q=abc&&fbclid=1",
                "https://example.com/?q=abc",
            ),
            (
                "https://user:pw@example.com:8443/p?utm_term=x&k",
                "https://user:pw@example.com:8443/p?k",
            ),
            (
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ&si=AbCdEf",
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            ),
            (
                "https://youtu.be/dQw4w9WgXcQ?si=AbCdEf&t=42",
                "https://youtu.be/dQw4w9WgXcQ?t=42",
            ),
            (
                "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC?si=a1b2c3",
                "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC",
            ),
            (
                "https://twitter.com/jack/status/20?ref_src=twsrc%5Etfw",
                "https://twitter.com/jack/status/20",
            ),
            (
                "https://x.com/jack/status/20?s=20&t=abc",
                "https://x.com/jack/status/20",
            ),
            (
                "https://www.instagram.com/p/abc/?igshid=MzRl",
                "https://www.instagram.com/p/abc/",
            ),
            (
                "https://www.amazon.com/dp/B0C1?ref_=ast_sto_dp&pd_rd_w=x&th=1",
                "https://www.amazon.com/dp/B0C1?th=1",
            ),
        ] {
            assert_eq!(strip(dirty), clean, "{dirty}");
        }
    }

    #[test]
    fn what_a_page_needs_stays_exactly_as_it_was() {
        for text in [
            "https://example.com/search?q=utm_source",
            "https://example.com/?b=2&a=1",
            "https://example.com/path",
            "https://example.com/?q=abc&",
            "https://example.com/a#frag?utm_medium=y",
            "https://www.google.com/search?q=si&s=1&t=2&ref=a&source=b", // other sites' meanings
            "https://docs.example/page?si=keep",
            "copper://command/translate?utm_source=x",
            "file:///tmp/a.html?fbclid=1",
            "not a url?utm_source=x",
        ] {
            assert_eq!(strip(text), text);
        }
    }

    #[test]
    fn markdown_is_one_line_and_ends_in_the_right_place() {
        assert_eq!(
            markdown("Plain", "https://e.example/?a=1&b=2&fbclid=3"),
            "[Plain](https://e.example/?a=1&b=2)"
        );
        assert_eq!(
            markdown("", "https://e.example/?utm_source=x"),
            "[https://e.example/](https://e.example/)"
        );
        assert_eq!(
            markdown("Shop [sale] \\o/", "https://shop.example/p"),
            "[Shop \\[sale\\] \\\\o/](https://shop.example/p)"
        );
        assert_eq!(
            markdown(
                "Up\n\n  Film ",
                "https://en.wikipedia.org/wiki/Up_(2009_film)"
            ),
            "[Up Film](https://en.wikipedia.org/wiki/Up_%282009_film%29)"
        );
    }

    #[test]
    fn highlight_puts_the_quote_after_the_pages_own_fragment() {
        let url = "https://e.example/a?utm_source=x#intro";
        assert_eq!(
            highlight(url, "  Hello,  world - again & more ").as_deref(),
            Some("https://e.example/a#intro:~:text=Hello%2C%20world%20%2D%20again%20%26%20more")
        );
        // Across paragraphs: the first and the last five words.
        assert_eq!(
            highlight(
                "https://e.example/",
                "one two three four five six\nseven eight nine ten eleven twelve"
            )
            .as_deref(),
            Some(
                "https://e.example/#:~:text=one%20two%20three%20four%20five,eight%20nine%20ten%20eleven%20twelve"
            )
        );
        // An older directive is replaced, not stacked.
        assert_eq!(
            highlight("https://e.example/#:~:text=old", "new").as_deref(),
            Some("https://e.example/#:~:text=new")
        );
        assert_eq!(highlight(url, " \n "), None);
    }
}
