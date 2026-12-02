//! Split view: two or three pages side by side, or stacked (Mac
//! `Fork/Split.swift`, `SplitPane.swift`, copper-browser/Copper#214).
//!
//! The row of tabs is unchanged: one tab is the active one, as ever, and
//! the others in its split are shown beside (or under) it. Clicking into
//! another pane makes that one active; the panes stay where they are.
//!
//! A kept split lives on its tabs, the way the session writes it: every
//! pane carries the same token (`Tab::split`) and its place
//! (`Tab::pane`: order, stacked, share). A split comes up whenever one of
//! its tabs is picked and every pane is in the window's row
//! ([`shown`]); picking a tab outside it shows that tab alone, the split
//! kept for later.

use copper_core::Browser;
use copper_core::browser::TabId;
use copper_core::session::SplitSlot;

/// Ardia's limit, and about what a laptop screen holds (`Split.most`).
pub const MOST: usize = 3;
/// A pane never gets narrower than this, however far a divider is pulled
/// (`SplitMetrics.least`).
pub const LEAST: f64 = 220.0;
/// Nor, stacked, shorter than this (`SplitMetrics.leastTall`).
pub const LEAST_TALL: f64 = 140.0;
/// The air between two panes (`SplitMetrics.gutter`).
pub const GUTTER: f64 = 8.0;
/// How wide the invisible line between panes is to the pointer
/// (`SplitMetrics.grip`).
pub const GRIP: f64 = 18.0;
/// How far in from an edge counts as at it, as a fraction of the page
/// (`SplitDrop.reach`).
pub const REACH: f64 = 0.3;

/// One kept split: its tabs in screen order (left to right, or top to
/// bottom when stacked) and each one's share of the span, summing to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub token: String,
    pub tabs: Vec<TabId>,
    pub stacked: bool,
    pub shares: Vec<f64>,
}

impl Layout {
    /// `shares` made whole, or even when they don't fit `tabs`.
    pub fn new(token: String, tabs: Vec<TabId>, stacked: bool, shares: Option<Vec<f64>>) -> Self {
        let n = tabs.len();
        let shares = shares
            .filter(|s| s.len() == n && s.iter().all(|x| *x > 0.0 && x.is_finite()))
            .map(|s| {
                let sum: f64 = s.iter().sum();
                s.into_iter().map(|x| x / sum).collect()
            })
            .unwrap_or_else(|| even(n));
        Layout {
            token,
            tabs,
            stacked,
            shares,
        }
    }

    /// One more pane at `index`; the panes take even shares.
    pub fn insert(&mut self, id: TabId, index: usize) {
        self.tabs.insert(index.min(self.tabs.len()), id);
        self.shares = even(self.tabs.len());
    }

    /// Out, its room shared by the rest in proportion.
    pub fn remove(&mut self, id: &TabId) {
        let Some(i) = self.tabs.iter().position(|t| t == id) else {
            return;
        };
        self.tabs.remove(i);
        self.shares.remove(i);
        let sum: f64 = self.shares.iter().sum();
        self.shares = if sum > 0.0 {
            self.shares.iter().map(|s| s / sum).collect()
        } else {
            even(self.tabs.len())
        };
    }

    /// Where `id` sits, for the session: its place, stacked, its share
    /// (rounded to thousandths, as the Mac writes it).
    pub fn slot(&self, id: &TabId) -> Option<SplitSlot> {
        let at = self.tabs.iter().position(|t| t == id)?;
        Some(SplitSlot {
            at,
            stacked: self.stacked.then_some(true),
            share: Some((self.shares[at] * 1000.0).round() / 1000.0),
        })
    }
}

/// `count` even shares.
pub fn even(count: usize) -> Vec<f64> {
    vec![1.0 / count.max(1) as f64; count]
}

/// Every tab, pins then each space's row, in order.
fn ordered(b: &Browser) -> Vec<TabId> {
    let mut v: Vec<TabId> = b.pins().iter().map(|t| t.id.clone()).collect();
    for r in b.rows() {
        v.extend(r.tabs.iter().cloned());
    }
    v
}

/// The kept split `id` is in, as its tabs say: in the order their slots
/// give (else the row's), three at most, shares made whole. `None` for a
/// tab in no split, or the last one left of one.
pub fn layout_of(b: &Browser, id: &TabId) -> Option<Layout> {
    let token = b.tab(id)?.split.clone()?;
    let mut tabs: Vec<(TabId, Option<SplitSlot>)> = ordered(b)
        .into_iter()
        .filter_map(|t| {
            let tab = b.tab(&t)?;
            (tab.split.as_deref() == Some(&token)).then(|| (t, tab.pane.clone()))
        })
        .collect();
    if tabs.iter().all(|(_, s)| s.is_some()) {
        tabs.sort_by_key(|(_, s)| s.as_ref().map_or(0, |s| s.at));
    }
    tabs.truncate(MOST);
    if tabs.len() < 2 || !tabs.iter().any(|(t, _)| t == id) {
        return None;
    }
    let stacked = tabs
        .iter()
        .any(|(_, s)| s.as_ref().and_then(|s| s.stacked) == Some(true));
    let shares: Option<Vec<f64>> = tabs
        .iter()
        .map(|(_, s)| s.as_ref().and_then(|s| s.share))
        .collect();
    Some(Layout::new(
        token,
        tabs.into_iter().map(|(t, _)| t).collect(),
        stacked,
        shares,
    ))
}

/// The split on the stage: the active tab's, when every pane is in the
/// window's row (pins and the current space). Else the tab shows alone.
pub fn shown(b: &Browser) -> Option<Layout> {
    let active = b.active_id()?;
    let layout = layout_of(b, &active)?;
    let here: Vec<TabId> = b.visible().iter().map(|t| t.id.clone()).collect();
    layout
        .tabs
        .iter()
        .all(|t| here.contains(t))
        .then_some(layout)
}

/// Whether `id` is in a pane on the stage.
pub fn on_stage(b: &Browser, id: &TabId) -> bool {
    shown(b).is_some_and(|l| l.tabs.contains(id))
}

/// Write `layout` onto its tabs (a split of fewer than two is no split:
/// its tabs are cleared).
pub fn write(b: &mut Browser, layout: &Layout) {
    let keep = layout.tabs.len() >= 2;
    for id in &layout.tabs {
        let slot = layout.slot(id);
        let token = layout.token.clone();
        b.update_tab(id, |t| {
            t.split = keep.then_some(token);
            t.pane = if keep { slot } else { None };
        });
    }
}

/// A tab is in one split at most: out of any it was in. A split left with
/// one tab ends.
pub fn free(b: &mut Browser, id: &TabId) {
    if let Some(mut layout) = layout_of(b, id) {
        layout.remove(id);
        write(b, &layout);
    }
    if b.tab(id)
        .is_some_and(|t| t.split.is_some() || t.pane.is_some())
    {
        b.update_tab(id, |t| {
            t.split = None;
            t.pane = None;
        });
    }
}

/// Every split as the Mac restores it: tabs that came back carrying the
/// same token, in their slots' order, three at most; any tab left over
/// (a fourth pane, a split of one) loses its token.
pub fn tidy(b: &mut Browser) {
    let mut done: Vec<String> = Vec::new();
    for id in ordered(b) {
        let Some(token) = b.tab(&id).and_then(|t| t.split.clone()) else {
            continue;
        };
        if done.contains(&token) {
            continue;
        }
        done.push(token.clone());
        let layout = layout_of(b, &id);
        let keep: Vec<TabId> = layout.as_ref().map(|l| l.tabs.clone()).unwrap_or_default();
        let strays: Vec<TabId> = b
            .all_tabs()
            .filter(|t| t.split.as_deref() == Some(&token) && !keep.contains(&t.id))
            .map(|t| t.id.clone())
            .collect();
        for s in strays {
            b.update_tab(&s, |t| {
                t.split = None;
                t.pane = None;
            });
        }
        if let Some(l) = layout {
            write(b, &l);
        }
    }
}

/// Which edge of the page a pane goes at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Leading,
    Trailing,
    Top,
    Bottom,
}

/// Why a split could not be made, in the Mac's words.
pub const NOTHING_TO_SPLIT: &str = "Nothing to split with — open another tab";
pub const FULL: &str = "A split holds three panes";

/// A split made with `tab` beside `anchor` — at `edge` of it. With a split
/// already on the stage around `anchor`, `tab` joins it as one more pane
/// at that end. `Err` says why not.
pub fn open(b: &mut Browser, anchor: &TabId, tab: &TabId, edge: Edge) -> Result<(), &'static str> {
    if anchor == tab || b.tab(tab).is_none() || b.tab(anchor).is_none() {
        return Err(NOTHING_TO_SPLIT);
    }
    let first = matches!(edge, Edge::Leading | Edge::Top);
    if let Some(layout) = layout_of(b, anchor) {
        if layout.tabs.contains(tab) {
            return Ok(());
        }
        let at = if first { 0 } else { layout.tabs.len() };
        return join(b, anchor, tab, at);
    }
    free(b, tab);
    let tabs = if first {
        vec![tab.clone(), anchor.clone()]
    } else {
        vec![anchor.clone(), tab.clone()]
    };
    let stacked = matches!(edge, Edge::Top | Edge::Bottom);
    let layout = Layout::new(copper_core::ids::new_uuid(), tabs, stacked, None);
    write(b, &layout);
    Ok(())
}

/// One more pane in `anchor`'s split, at `position`: even shares.
pub fn join(
    b: &mut Browser,
    anchor: &TabId,
    tab: &TabId,
    position: usize,
) -> Result<(), &'static str> {
    let Some(mut layout) = layout_of(b, anchor) else {
        return open(b, anchor, tab, Edge::Trailing);
    };
    if layout.tabs.contains(tab) {
        return Ok(());
    }
    if layout.tabs.len() >= MOST {
        return Err(FULL);
    }
    free(b, tab);
    layout.insert(tab.clone(), position);
    write(b, &layout);
    Ok(())
}

/// What an Alt-click on a link says when the split can't take it.
pub const LINK_FULL: &str = "Opened in a new tab — a split holds three panes";
pub const LINK_BEHIND: &str = "Opened in the background";

/// An Alt-click on a link in `source`'s page opened it in `tab`: a new pane
/// beside the one it was clicked in (`Split.openLink`). `Err`: it stays a
/// tab in the background, and why.
pub fn open_link(b: &mut Browser, source: &TabId, tab: &TabId) -> Result<(), &'static str> {
    if let Some(l) = shown(b)
        && let Some(at) = l.tabs.iter().position(|t| t == source)
    {
        if l.tabs.len() >= MOST {
            return Err(LINK_FULL);
        }
        return join(b, source, tab, at + 1);
    }
    if b.active_id().as_ref() == Some(source) {
        free(b, source);
        return open(b, source, tab, Edge::Trailing);
    }
    Err(LINK_BEHIND)
}

/// The message handler an Alt-click on a link posts its address to, in
/// Copper's own world of the page (never the page's).
pub const ALT_CLICK: &str = "copperSplit";

/// The world the Alt-click listener runs in.
pub fn alt_click_world() -> copper_engine::World {
    copper_engine::World::isolated("copper-split")
}

/// Alt+click on a link (Mac ⌥-click): the address goes to Copper instead
/// of the page, to open beside it. Windows' Chromium would save the link.
pub fn alt_click_script() -> copper_engine::UserScript {
    let source = format!(
        "(() => {{ if (window.__copperSplit) return; window.__copperSplit = true; \
         addEventListener('click', (e) => {{ \
           if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.button !== 0) return; \
           const a = e.target && e.target.closest ? e.target.closest('a[href]') : null; \
           if (!a || !/^https?:/i.test(a.href)) return; \
           e.preventDefault(); e.stopImmediatePropagation(); \
           window.webkit.messageHandlers.{ALT_CLICK}.postMessage(a.href); \
         }}, true); }})();"
    );
    copper_engine::UserScript {
        source,
        injection_time: copper_engine::InjectionTime::DocumentStart,
        frames: copper_engine::Frames::TopOnly,
        world: alt_click_world(),
        allow_list: Vec::new(),
        block_list: Vec::new(),
    }
}

/// Listen for Alt-clicks on links in `page`.
pub fn dress<V: copper_engine::PageView>(page: &V) {
    page.add_message_handler(ALT_CLICK, &alt_click_world());
    page.add_user_script(&alt_click_script());
}

/// The address an Alt-click message carries: a web page's only.
pub fn alt_clicked(body: &serde_json::Value) -> Option<String> {
    let text = body.as_str()?;
    let url = url::Url::parse(text).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// Ctrl+Shift+D: a split on the stage closes; else the active tab splits
/// with the tab after it in the row (or before it, at the end).
pub fn toggle(b: &mut Browser) -> Result<(), &'static str> {
    let active = b.active_id().ok_or(NOTHING_TO_SPLIT)?;
    if shown(b).is_some() {
        close(b, &active);
        return Ok(());
    }
    let row: Vec<TabId> = b.visible().iter().map(|t| t.id.clone()).collect();
    let here = row
        .iter()
        .position(|t| *t == active)
        .ok_or(NOTHING_TO_SPLIT)?;
    let other = row
        .get(here + 1)
        .or_else(|| here.checked_sub(1).and_then(|i| row.get(i)))
        .ok_or(NOTHING_TO_SPLIT)?
        .clone();
    // The active tab's old split, if one of its panes is elsewhere, ends.
    free(b, &active);
    open(b, &active, &other, Edge::Trailing)
}

/// Close Split View, Separate All Panes: the split ends, its tabs go back
/// to being tabs.
pub fn close(b: &mut Browser, id: &TabId) {
    if let Some(layout) = layout_of(b, id) {
        for t in &layout.tabs {
            b.update_tab(t, |t| {
                t.split = None;
                t.pane = None;
            });
        }
    }
}

/// One pane out of the split, its tab kept; two panes, and the split ends.
pub fn separate(b: &mut Browser, id: &TabId) {
    match layout_of(b, id) {
        Some(l) if l.tabs.len() <= 2 => close(b, id),
        Some(_) => free(b, id),
        None => {}
    }
}

fn edit(b: &mut Browser, id: &TabId, f: impl FnOnce(&mut Layout)) {
    if let Some(mut layout) = layout_of(b, id) {
        f(&mut layout);
        write(b, &layout);
    }
}

/// The panes in the other order.
pub fn flip(b: &mut Browser, id: &TabId) {
    edit(b, id, |l| {
        l.tabs.reverse();
        l.shares.reverse();
    });
}

/// Side by side ↔ stacked.
pub fn rotate(b: &mut Browser, id: &TabId) {
    edit(b, id, |l| l.stacked = !l.stacked);
}

/// Every pane the same size (a double-click on a divider).
pub fn even_out(b: &mut Browser, id: &TabId) {
    edit(b, id, |l| l.shares = even(l.tabs.len()));
}

/// The divider after pane `divider` pulled to `at` along a span of
/// `span` points (gutters taken out), each pane kept at least `least`.
pub fn pull(b: &mut Browser, id: &TabId, divider: usize, at: f64, span: f64, least: f64) {
    let span = span.max(1.0);
    edit(b, id, |l| {
        l.shares = pulled(&l.shares, divider, at / span, least / span);
    });
}

/// The shares once the divider after pane `i` is at `at` (a fraction of
/// the span from its start). Only the two panes it parts change, and
/// neither gets less than `least`.
pub fn pulled(shares: &[f64], i: usize, at: f64, least: f64) -> Vec<f64> {
    if i + 1 >= shares.len() {
        return shares.to_vec();
    }
    let before: f64 = shares[..i].iter().sum();
    let pair = shares[i] + shares[i + 1];
    let least = least.min(pair / 2.0);
    let cut = (before + pair - least).min((before + least).max(at));
    let mut out = shares.to_vec();
    out[i] = cut - before;
    out[i + 1] = before + pair - cut;
    out
}

/// Each pane's length along a span: its share, but never under `least`
/// (taken from the panes with room to spare, in proportion), so a small
/// window doesn't squeeze one pane to nothing.
pub fn lengths(shares: &[f64], span: f64, least: f64) -> Vec<f64> {
    if shares.is_empty() {
        return Vec::new();
    }
    let n = shares.len() as f64;
    let sum: f64 = shares.iter().map(|s| s.max(0.0)).sum();
    let fair: Vec<f64> = if sum > 0.0 {
        shares.iter().map(|s| s.max(0.0) / sum).collect()
    } else {
        even(shares.len())
    };
    let least = least.min(span / n);
    let mut out: Vec<f64> = fair.iter().map(|f| f * span).collect();
    let short: Vec<bool> = out.iter().map(|l| *l < least).collect();
    if !short.contains(&true) {
        return out;
    }
    let need: f64 = out
        .iter()
        .zip(&short)
        .filter(|(_, s)| **s)
        .map(|(l, _)| least - l)
        .sum();
    let room: f64 = out
        .iter()
        .zip(&short)
        .filter(|(_, s)| !**s)
        .map(|(l, _)| l - least)
        .sum();
    for (l, s) in out.iter_mut().zip(&short) {
        *l = if *s {
            least
        } else {
            *l - (*l - least) / room.max(0.0001) * need
        };
    }
    out
}

/// A rectangle, in the window's points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

/// The panes' frames inside the page area `area`: along its width (or,
/// stacked, its height) by [`lengths`], a gutter between them.
pub fn frames(layout: &Layout, area: Rect) -> Vec<Rect> {
    let n = layout.tabs.len();
    if n == 0 {
        return Vec::new();
    }
    let gaps = GUTTER * (n - 1) as f64;
    let (span, least) = if layout.stacked {
        (area.h - gaps, LEAST_TALL)
    } else {
        (area.w - gaps, LEAST)
    };
    let mut at = 0.0;
    lengths(&layout.shares, span.max(0.0), least)
        .into_iter()
        .map(|len| {
            let r = if layout.stacked {
                Rect {
                    x: area.x,
                    y: area.y + at,
                    w: area.w,
                    h: len,
                }
            } else {
                Rect {
                    x: area.x + at,
                    y: area.y,
                    w: len,
                    h: area.h,
                }
            };
            at += len + GUTTER;
            r
        })
        .collect()
}

/// The edge of `frame` a point is at, among those a split of `count` panes
/// (1: none yet) can still grow from: left, right or bottom for a page
/// alone, along the split's axis after — `None` in the middle, off the
/// page, or when the split is full (`SplitDrop.zone`).
pub fn zone(x: f64, y: f64, frame: Rect, count: usize, stacked: bool) -> Option<Edge> {
    if !frame.contains(x, y) || count >= MOST || frame.w <= 0.0 || frame.h <= 0.0 {
        return None;
    }
    let edges: &[Edge] = if count <= 1 {
        &[Edge::Leading, Edge::Trailing, Edge::Bottom]
    } else if stacked {
        &[Edge::Top, Edge::Bottom]
    } else {
        &[Edge::Leading, Edge::Trailing]
    };
    let near = |e: Edge| match e {
        Edge::Leading => (x - frame.x) / frame.w,
        Edge::Trailing => (frame.x + frame.w - x) / frame.w,
        Edge::Top => (y - frame.y) / frame.h,
        Edge::Bottom => (frame.y + frame.h - y) / frame.h,
    };
    let edge = edges
        .iter()
        .copied()
        .min_by(|a, b| near(*a).total_cmp(&near(*b)))?;
    (near(edge) <= REACH).then_some(edge)
}

/// The new pane's place in a page area `w` × `h`: an even share along the
/// axis, at that edge (`SplitDrop.place`).
pub fn place(edge: Edge, w: f64, h: f64, count: usize) -> Rect {
    let n = (count.max(1) + 1) as f64;
    match edge {
        Edge::Leading => Rect {
            x: 0.0,
            y: 0.0,
            w: w / n,
            h,
        },
        Edge::Trailing => Rect {
            x: w - w / n,
            y: 0.0,
            w: w / n,
            h,
        },
        Edge::Top => Rect {
            x: 0.0,
            y: 0.0,
            w,
            h: h / n,
        },
        Edge::Bottom => Rect {
            x: 0.0,
            y: h - h / n,
            w,
            h: h / n,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use copper_core::browser::OpenOptions;
    use copper_core::session::{SessionEntry, SessionShape};

    fn close_to(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.001
    }

    /// Mac `SplitPanesTests.lengths`.
    #[test]
    fn lengths_follow_the_shares_and_a_small_window_never_squeezes_a_pane() {
        assert_eq!(lengths(&[0.5, 0.5], 1000.0, 220.0), vec![500.0, 500.0]);
        let squeezed = lengths(&[0.05, 0.95], 1000.0, 220.0);
        assert!(close_to(squeezed[0], 220.0) && close_to(squeezed[1], 780.0));
        let small = lengths(&[0.1, 0.45, 0.45], 500.0, 220.0);
        assert!(
            small.iter().all(|l| *l >= 500.0 / 3.0 - 0.001),
            "three panes in 500: a third each at worst"
        );
        assert!(close_to(small.iter().sum(), 500.0));
        assert!(lengths(&[], 500.0, 220.0).is_empty());
    }

    /// Mac `SplitPanesTests.pulled`.
    #[test]
    fn a_divider_moves_only_the_two_panes_it_parts() {
        let third = 1.0 / 3.0;
        let moved = pulled(&[third, third, third], 0, 0.5, 0.1);
        assert!(
            close_to(moved[0], 0.5) && close_to(moved[1], 2.0 * third - 0.5) && moved[2] == third
        );
        let stopped = pulled(&[third, third, third], 1, 0.99, 0.2);
        assert!(close_to(stopped[2], 0.2) && stopped[0] == third);
        assert!(close_to(stopped.iter().sum(), 1.0));
        assert_eq!(
            pulled(&[0.5, 0.5], 1, 0.3, 0.1),
            vec![0.5, 0.5],
            "no pane after the last"
        );
    }

    /// Mac `SplitPanesTests.zones`.
    #[test]
    fn a_row_over_the_page_lands_at_the_edge_it_is_near() {
        let page = Rect {
            x: 100.0,
            y: 50.0,
            w: 1000.0,
            h: 800.0,
        };
        assert_eq!(zone(150.0, 450.0, page, 1, false), Some(Edge::Leading));
        assert_eq!(zone(1050.0, 450.0, page, 1, false), Some(Edge::Trailing));
        assert_eq!(zone(600.0, 820.0, page, 1, false), Some(Edge::Bottom));
        assert_eq!(zone(600.0, 450.0, page, 1, false), None, "the middle");
        assert_eq!(zone(50.0, 450.0, page, 1, false), None, "off the page");
        assert_eq!(
            zone(600.0, 820.0, page, 2, false),
            None,
            "a row grows sideways"
        );
        assert_eq!(zone(1050.0, 450.0, page, 2, false), Some(Edge::Trailing));
        assert_eq!(zone(600.0, 80.0, page, 2, true), Some(Edge::Top));
        assert_eq!(
            zone(150.0, 450.0, page, 2, true),
            None,
            "a stack grows up and down"
        );
        assert_eq!(zone(1050.0, 450.0, page, 3, false), None, "three is full");
        assert_eq!(
            place(Edge::Trailing, 900.0, 600.0, 2),
            Rect {
                x: 600.0,
                y: 0.0,
                w: 300.0,
                h: 600.0
            }
        );
        assert_eq!(
            place(Edge::Bottom, 900.0, 600.0, 1),
            Rect {
                x: 0.0,
                y: 300.0,
                w: 900.0,
                h: 300.0
            }
        );
    }

    fn browser(n: usize) -> (Browser, Vec<TabId>) {
        let mut b = Browser::new();
        let ids: Vec<TabId> = (0..n)
            .map(|i| {
                b.open_tab(
                    &format!("https://t{i}.test/"),
                    OpenOptions {
                        foreground: i == 0,
                        ..Default::default()
                    },
                )
            })
            .collect();
        (b, ids)
    }

    fn slot(at: usize, stacked: bool, share: f64) -> Option<SplitSlot> {
        Some(SplitSlot {
            at,
            stacked: stacked.then_some(true),
            share: Some(share),
        })
    }

    /// Mac `SplitPanesTests.session`.
    #[test]
    fn a_kept_split_rides_in_the_session_order_stacked_and_shares_come_back() {
        let (mut b, ids) = browser(4);
        let (a, bb, c) = (&ids[0], &ids[1], &ids[2]);
        for (id, s) in [
            (a, slot(2, true, 0.5)),
            (bb, slot(0, true, 0.2)),
            (c, slot(1, true, 0.3)),
        ] {
            b.update_tab(id, |t| {
                t.split = Some("T".into());
                t.pane = s;
            });
        }
        let l = layout_of(&b, a).unwrap();
        assert_eq!(l.tabs, vec![bb.clone(), c.clone(), a.clone()]);
        assert!(l.stacked);
        assert!(
            l.shares
                .iter()
                .zip([0.2, 0.3, 0.5])
                .all(|(x, y)| close_to(*x, y))
        );
        assert_eq!(l.slot(c), slot(1, true, 0.3));
        // Through the session file and back.
        let shape = b.to_session();
        let text = serde_json::to_string(&shape).unwrap();
        let back = Browser::from_session(&serde_json::from_str::<SessionShape>(&text).unwrap());
        let url = |b: &Browser, id: &TabId| b.tab(id).unwrap().url.clone();
        let first = back
            .all_tabs()
            .find(|t| t.split.is_some())
            .unwrap()
            .id
            .clone();
        let l2 = layout_of(&back, &first).unwrap();
        assert!(l2.stacked);
        assert_eq!(
            l2.tabs.iter().map(|t| url(&back, t)).collect::<Vec<_>>(),
            [bb, c, a].map(|t| url(&b, t))
        );
        // A pane closed since: the other two are still a split, made whole.
        b.close_tab(c, true);
        let left = layout_of(&b, a).unwrap();
        assert_eq!(left.tabs, vec![bb.clone(), a.clone()]);
        assert_eq!(left.slot(a).unwrap().at, 1);
        assert!(close_to(left.shares[1], 0.714));
        b.close_tab(bb, true);
        assert_eq!(layout_of(&b, a), None, "a split of one is no split");
        // An old file's four tabs with one token, no slots: three, even,
        // side by side; the fourth loses its token.
        let (mut b, ids) = browser(4);
        for id in &ids {
            b.update_tab(id, |t| t.split = Some("OLD".into()));
        }
        tidy(&mut b);
        let row: Vec<TabId> = b.visible().iter().map(|t| t.id.clone()).collect();
        let l = layout_of(&b, &row[0]).unwrap();
        assert_eq!(
            l.tabs,
            row[..3].to_vec(),
            "three panes at most, in the row's order"
        );
        assert!(!l.stacked);
        assert!(l.shares.iter().all(|s| close_to(*s, 1.0 / 3.0)));
        assert_eq!(b.tab(&row[3]).unwrap().split, None);
        assert_eq!(layout_of(&b, &row[3]), None);
    }

    /// Mac `SplitPanesTests.entryCodes`.
    #[test]
    fn older_sessions_decode_and_a_panes_slot_round_trips() {
        let old = r#"{"url":"https://a.example/","title":"A","split":"6E4B1F7C-1F4B-4C1E-9D7A-3C2B1A0F9E8D"}"#;
        let entry: SessionEntry = serde_json::from_str(old).unwrap();
        assert!(entry.split.is_some() && entry.pane.is_none());
        let mut next = entry;
        next.pane = slot(1, true, 0.25);
        let text = serde_json::to_string(&next).unwrap();
        assert!(
            text.contains(r#""pane":{"at":1,"stacked":true,"share":0.25}"#),
            "{text}"
        );
        let back: SessionEntry = serde_json::from_str(&text).unwrap();
        assert_eq!(back.pane, slot(1, true, 0.25));
        // A side-by-side pane writes no `stacked`.
        let plain = SplitSlot {
            at: 0,
            stacked: None,
            share: Some(0.5),
        };
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"at":0,"share":0.5}"#
        );
    }

    #[test]
    fn toggle_opens_with_the_neighbour_and_closes_again() {
        let (mut b, ids) = browser(3);
        b.select(&ids[2]);
        assert_eq!(toggle(&mut b), Ok(()));
        let l = shown(&b).unwrap();
        assert_eq!(
            l.tabs,
            vec![ids[2].clone(), ids[1].clone()],
            "at the end: the one before"
        );
        assert!(!l.stacked);
        // Picking a pane keeps the split on the stage; picking another tab
        // shows it alone, the split kept for later.
        b.select(&ids[1]);
        assert!(shown(&b).is_some());
        b.select(&ids[0]);
        assert!(shown(&b).is_none());
        assert!(layout_of(&b, &ids[1]).is_some());
        b.select(&ids[2]);
        assert_eq!(toggle(&mut b), Ok(()));
        assert!(shown(&b).is_none() && layout_of(&b, &ids[2]).is_none());
        // One tab: nothing to split with.
        let (mut one, _) = browser(1);
        assert_eq!(toggle(&mut one), Err(NOTHING_TO_SPLIT));
    }

    #[test]
    fn three_panes_at_most_and_edges_choose_the_place() {
        let (mut b, ids) = browser(4);
        assert_eq!(open(&mut b, &ids[0], &ids[1], Edge::Bottom), Ok(()));
        let l = layout_of(&b, &ids[0]).unwrap();
        assert!(l.stacked && l.tabs == vec![ids[0].clone(), ids[1].clone()]);
        assert_eq!(open(&mut b, &ids[0], &ids[2], Edge::Top), Ok(()));
        let l = layout_of(&b, &ids[0]).unwrap();
        assert_eq!(l.tabs, vec![ids[2].clone(), ids[0].clone(), ids[1].clone()]);
        assert!(l.shares.iter().all(|s| close_to(*s, 1.0 / 3.0)));
        assert_eq!(open(&mut b, &ids[0], &ids[3], Edge::Trailing), Err(FULL));
        assert_eq!(layout_of(&b, &ids[3]), None);
        flip(&mut b, &ids[0]);
        assert_eq!(
            layout_of(&b, &ids[0]).unwrap().tabs,
            vec![ids[1].clone(), ids[0].clone(), ids[2].clone()]
        );
        rotate(&mut b, &ids[0]);
        assert!(!layout_of(&b, &ids[0]).unwrap().stacked);
        pull(&mut b, &ids[0], 0, 500.0, 1000.0, 100.0);
        let l = layout_of(&b, &ids[0]).unwrap();
        assert!(close_to(l.shares[0], 0.5));
        even_out(&mut b, &ids[0]);
        assert!(
            layout_of(&b, &ids[0])
                .unwrap()
                .shares
                .iter()
                .all(|s| close_to(*s, 1.0 / 3.0))
        );
        // Separating one of three leaves two; one of two ends the split.
        separate(&mut b, &ids[1]);
        assert_eq!(layout_of(&b, &ids[1]), None);
        assert_eq!(layout_of(&b, &ids[0]).unwrap().tabs.len(), 2);
        separate(&mut b, &ids[0]);
        assert!(layout_of(&b, &ids[0]).is_none() && layout_of(&b, &ids[2]).is_none());
        // A tab joining another split leaves its old one.
        open(&mut b, &ids[0], &ids[1], Edge::Trailing).unwrap();
        open(&mut b, &ids[2], &ids[3], Edge::Trailing).unwrap();
        open(&mut b, &ids[0], &ids[3], Edge::Trailing).unwrap();
        assert_eq!(layout_of(&b, &ids[0]).unwrap().tabs.len(), 3);
        assert_eq!(
            layout_of(&b, &ids[2]),
            None,
            "its partner left: a split of one"
        );
    }

    #[test]
    fn an_alt_click_opens_a_pane_beside_the_page_it_was_in() {
        let (mut b, ids) = browser(5);
        let active = b.active_id().unwrap();
        // Alone: a split with the new tab after it.
        assert_eq!(open_link(&mut b, &active, &ids[1]), Ok(()));
        assert_eq!(
            shown(&b).unwrap().tabs,
            vec![active.clone(), ids[1].clone()]
        );
        // In a split: one more pane right after the one clicked in.
        assert_eq!(open_link(&mut b, &active, &ids[2]), Ok(()));
        assert_eq!(
            shown(&b).unwrap().tabs,
            vec![active.clone(), ids[2].clone(), ids[1].clone()]
        );
        // Full: a tab in the background.
        assert_eq!(open_link(&mut b, &active, &ids[3]), Err(LINK_FULL));
        assert_eq!(layout_of(&b, &ids[3]), None);
        // Not the page in front: the background.
        assert_eq!(open_link(&mut b, &ids[4], &ids[3]), Err(LINK_BEHIND));
        assert_eq!(
            alt_clicked(&serde_json::json!("https://a.example/x")).as_deref(),
            Some("https://a.example/x")
        );
        assert_eq!(alt_clicked(&serde_json::json!("javascript:alert(1)")), None);
        assert_eq!(alt_clicked(&serde_json::json!(5)), None);
        let script = alt_click_script();
        assert!(script.source.contains("messageHandlers.copperSplit"));
        assert_eq!(script.world, alt_click_world());
    }

    #[test]
    fn frames_lay_the_panes_out_with_a_gutter() {
        let l = Layout::new("T".into(), vec![TabId::new(), TabId::new()], false, None);
        let area = Rect {
            x: 10.0,
            y: 20.0,
            w: 1008.0,
            h: 600.0,
        };
        let f = frames(&l, area);
        assert_eq!(f.len(), 2);
        assert!(close_to(f[0].x, 10.0) && close_to(f[0].w, 500.0));
        assert!(close_to(f[1].x, 518.0) && close_to(f[1].w, 500.0));
        let stacked = Layout { stacked: true, ..l };
        let f = frames(&stacked, area);
        assert!(close_to(f[1].y, 20.0 + 296.0 + 8.0) && close_to(f[1].w, 1008.0));
    }
}
