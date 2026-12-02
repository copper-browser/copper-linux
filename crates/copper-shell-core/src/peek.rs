//! Peek (Mac: `Fork/Peek.swift`): ⇧-click a link and it opens in a card
//! over the page you are on rather than taking you away from it. With
//! Settings › General › "Peek at links from pins" ([`PINS`]) on, a plain
//! click in a pinned tab on a link to another site peeks too, so a pin
//! stays on its own site.
//!
//! The Mac decides in WebKit's navigation policy; here a small page script
//! ([`script`]) takes the click after the page's own handlers (a click the
//! page already handled, `defaultPrevented`, is left alone) and posts the
//! address to [`HANDLER`]. The card itself is the platform's.

use copper_engine::{Frames, InjectionTime, UserScript, World};

/// The message handler the script posts a peeked address to.
pub const HANDLER: &str = "copperPeek";

/// The settings key: a pinned tab's links to other sites peek (off by
/// default; the Mac's `peek.pins`).
pub const PINS: &str = "peek.pins";

/// The page script: ⇧-click peeks; with `pins` (a pinned tab, the setting
/// on) a plain click on a link to another site (`Fork.brand`) peeks too.
pub fn script(pins: bool) -> UserScript {
    let mut s = UserScript::new(SCRIPT.replace("__PINS__", if pins { "true" } else { "false" }));
    s.injection_time = InjectionTime::DocumentStart;
    s.frames = Frames::TopOnly;
    s.world = World::Page;
    s
}

const SCRIPT: &str = r#"(() => {
  if (window.__copperPeek) return;
  window.__copperPeek = true;
  var pins = __PINS__;
  var brand = function (host) {
    var p = (host || '').toLowerCase().split('.');
    if (p[0] === 'www') p.shift();
    var n = p.length, two = ['co', 'com', 'org', 'net', 'ac', 'gov', 'edu'];
    if (n >= 3 && two.indexOf(p[n - 2]) >= 0 && p[n - 1].length === 2) return p[n - 3];
    return n >= 2 ? p[n - 2] : (p[0] || '');
  };
  addEventListener('click', function (e) {
    if (e.defaultPrevented || e.button !== 0) return;
    var h = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.copperPeek;
    var a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
    if (!h || !a) return;
    var u;
    try { u = new URL(a.href, location.href); } catch (_) { return; }
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return;
    var other = e.ctrlKey || e.metaKey || e.altKey;
    var shift = e.shiftKey && !other;
    var plain = !e.shiftKey && !other && pins && brand(u.hostname) !== brand(location.hostname);
    if (!shift && !plain) return;
    e.preventDefault();
    h.postMessage(u.href);
  });
})();"#;

/// Whether a peeked address may open in the card: only web pages.
pub fn takes(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_knows_its_mode() {
        let on = script(true);
        assert!(on.source.contains("var pins = true;"));
        assert!(script(false).source.contains("var pins = false;"));
        assert!(on.source.contains(HANDLER));
        assert_eq!(on.frames, Frames::TopOnly);
        assert!(!on.source.contains("__PINS__"));
    }

    #[test]
    fn the_scripts_brand_is_tidys() {
        // The script's `brand` is `tidy::brand` without the capital: the
        // same hosts are the same site.
        for (a, b, same) in [
            ("docs.github.com", "github.com", true),
            ("www.bbc.co.uk", "news.bbc.co.uk", true),
            ("github.com", "gitlab.com", false),
        ] {
            assert_eq!(
                crate::tidy::brand(a) == crate::tidy::brand(b),
                same,
                "{a} {b}"
            );
        }
    }

    #[test]
    fn only_web_pages_peek() {
        assert!(takes("https://example.com/a"));
        assert!(takes("http://example.com"));
        assert!(!takes("javascript:alert(1)"));
        assert!(!takes("file:///C:/x"));
        assert!(!takes("not a url"));
    }
}
