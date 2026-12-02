//! Agents inside frames (Mac `Fork/MCP/Frames.swift`).
//!
//! Where the engine reaches a page's frames ([`Page::FRAMES`]), every frame
//! it can run script in has a number, f1, f2 … (the engine's, never reused on
//! the page). A snapshot is the page's with each frame's own snapshot under
//! its `- iframe` line, refs prefixed (`[ref=f3:e7]`), and acting on `f3:e7`
//! — or a selector with `frame: "f3"` — runs the helper in frame 3, while
//! real input goes to the page at the element's place: the frame's offset
//! added at each level up, the frame scrolled in, a cover over it named.
//! Each part is the document's own helper: in another origin's frame too.

use std::collections::HashMap;

use copper_engine::{Capture, CaptureRequest, InputEvent};
use copper_pagejs::page::{self as pj, FrameBox, FrameLine};
use serde_json::Value;

use crate::Failure;
use crate::host::Page;
use crate::tools::js;

/// The most of a frame's snapshot the page's shows (`Frames.parts`).
pub const PART_LIMIT: u32 = 200;

/// A frame named that isn't one.
pub const NOT_A_FRAME: &str =
    "frame must be a frame from browser_snapshot, like f2 (the [frame=f2] on an iframe line)";

/// A frame that has gone.
pub fn gone(frame: u32) -> String {
    format!(
        "frame f{frame} is not on the page any more. Take a fresh browser_snapshot — frames and refs change when the page does."
    )
}

/// `f3:e7` → (3, `e7`); a ref in the page itself → `None`.
pub fn split(reference: &str) -> Option<(u32, &str)> {
    let (frame, inner) = reference.split_once(':')?;
    let number = frame.strip_prefix('f')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((number.parse().ok()?, inner))
}

/// `f2` (or ` F2 `) → 2.
pub fn number(raw: &str) -> Result<u32, Failure> {
    let raw = raw.trim().to_lowercase();
    raw.strip_prefix('f')
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| Failure::new(NOT_A_FRAME))
}

/// One frame's part of a snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub number: u32,
    pub text: String,
    pub marks: Vec<FrameLine>,
}

/// The snapshot `text` of the document at `path` with each of its frames'
/// parts under that frame's line, indented one level, the line saying the
/// frame's name; nested frames the same way. A frame with no part (it
/// never answered) leaves its line as it was.
pub fn stitch(
    text: &str,
    marks: &[FrameLine],
    path: &[u32],
    parts: &HashMap<Vec<u32>, Part>,
) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let mut marks = marks.to_vec();
    marks.sort_by_key(|m| std::cmp::Reverse(m.line));
    for mark in marks {
        let mut at = path.to_vec();
        at.push(mark.at);
        let (Some(part), true) = (parts.get(&at), mark.line < lines.len()) else {
            continue;
        };
        let row = mark.line;
        let indent = format!(
            "{}  ",
            " ".repeat(lines[row].len() - lines[row].trim_start_matches(' ').len())
        );
        lines[row].push_str(&format!(" [frame=f{}]", part.number));
        let inner = stitch(&part.text, &part.marks, &at, parts);
        let inner = inner
            .split('\n')
            .filter(|l| !l.is_empty())
            .map(|l| format!("{indent}{l}"));
        lines.splice(row + 1..row + 1, inner);
    }
    lines.join("\n")
}

/// Every frame's part of a snapshot, by where the frame is, read at once.
pub async fn parts<P: Page>(page: &P, interactive: bool, limit: u32) -> HashMap<Vec<u32>, Part> {
    let reads = page.frames().await.into_iter().map(|number| async move {
        let framed = Framed::new(page.clone(), Some(number));
        let read = pj::snapshot_part(
            None,
            interactive,
            limit.min(PART_LIMIT),
            &format!("f{number}:"),
        );
        (number, js(&framed, &read).await)
    });
    futures_util::future::join_all(reads)
        .await
        .into_iter()
        .filter_map(|(number, read)| {
            // The page itself (or a frame that can't say where it is) is no part.
            let part = read.ok().filter(|p| !p.at.is_empty())?;
            let shot = part.shot;
            Some((
                part.at,
                Part {
                    number,
                    text: shot.text,
                    marks: shot.frames,
                },
            ))
        })
        .collect()
}

/// Where frame `frame`'s viewport starts in the page's (CSS px), with
/// `point` (in the frame's viewport) brought into view at each level; with
/// `hit`, what covers the frame there is an error.
pub async fn offset<P: Page>(
    page: &P,
    frame: u32,
    point: (f64, f64),
    hit: bool,
) -> Result<(f64, f64), Failure> {
    let mut path = js(&Framed::new(page.clone(), Some(frame)), &pj::where_()).await?;
    if path.is_empty() {
        return Err(Failure(gone(frame)));
    }
    // Who is at each place, read only when a frame is nested.
    let mut known: Option<HashMap<Vec<u32>, u32>> = None;
    let (mut ox, mut oy) = (0.0, 0.0);
    let (mut x, mut y) = point;
    while let Some(at) = path.pop() {
        let parent = if path.is_empty() {
            None
        } else {
            if known.is_none() {
                let mut places = HashMap::new();
                for number in page.frames().await {
                    let framed = Framed::new(page.clone(), Some(number));
                    if let Ok(place) = js(&framed, &pj::where_()).await {
                        places.insert(place, number);
                    }
                }
                known = Some(places);
            }
            let found = known.as_ref().and_then(|k| k.get(&path)).copied();
            Some(found.ok_or_else(|| Failure(gone(frame)))?)
        };
        let answer = js(
            &Framed::new(page.clone(), parent),
            &pj::frame_box(at, x, y, hit),
        )
        .await?;
        match answer {
            FrameBox::Found { x: bx, y: by } => {
                ox += bx;
                oy += by;
                x += bx;
                y += by;
            }
            FrameBox::Missing { error, cover } => {
                let then = if cover.is_some() {
                    "Close or dismiss what covers it first (find its button with browser_snapshot), then try again."
                } else {
                    "Scroll it into view, or take a fresh browser_snapshot."
                };
                return Err(Failure(format!("f{frame}: {error}. {then}")));
            }
        }
    }
    Ok((ox, oy))
}

/// A page seen through one of its frames (`None`: the page itself): the
/// curated calls run in that frame's document; pixels and input stay the
/// page's.
#[derive(Clone)]
pub struct Framed<P> {
    pub page: P,
    pub frame: Option<u32>,
}

impl<P: Page> Framed<P> {
    pub fn new(page: P, frame: Option<u32>) -> Self {
        Framed { page, frame }
    }
}

impl<P: Page> Page for Framed<P> {
    const AGENT_WORLD: bool = P::AGENT_WORLD;
    const FRAMES: bool = P::FRAMES;

    fn frames(&self) -> impl Future<Output = Vec<u32>> {
        self.page.frames()
    }

    fn call_in_frame(
        &self,
        frame: u32,
        body: &str,
        world: Option<&str>,
    ) -> impl Future<Output = Result<Value, String>> {
        self.page.call_in_frame(frame, body, world)
    }

    async fn call_async(&self, body: &str, world: Option<&str>) -> Result<Value, String> {
        match self.frame {
            Some(frame) => self.page.call_in_frame(frame, body, world).await,
            None => self.page.call_async(body, world).await,
        }
    }

    fn capture(&self, request: CaptureRequest) -> impl Future<Output = Result<Capture, String>> {
        self.page.capture(request)
    }

    fn input(&self, event: InputEvent) -> impl Future<Output = Result<(), String>> {
        self.page.input(event)
    }

    fn zoom(&self) -> f64 {
        self.page.zoom()
    }

    fn view_size(&self) -> (f64, f64) {
        self.page.view_size()
    }

    fn can_post_input(&self) -> bool {
        self.page.can_post_input()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use copper_engine::{Bitmap, Capture};
    use copper_pagejs::Script;
    use serde_json::json;

    /// A checkout page: frame f1 (`window[0]`) holds f2 (its `window[0]`);
    /// f1 starts at (100, 200) in the page, f2 at (5, 7) in f1. With
    /// `covered`, something is over f1.
    #[derive(Clone)]
    struct Checkout {
        covered: bool,
    }

    fn is(body: &str, script: Script) -> bool {
        body.contains(&format!("return ({})(", script.function()))
    }

    impl Checkout {
        fn answer(&self, frame: Option<u32>, body: &str) -> Result<Value, String> {
            let part = |at: Value, text: &str, frames: Value| json!({ "at": at, "shot": { "text": text, "frames": frames } });
            Ok(match frame {
                None if is(body, Script::SnapshotPart) => part(
                    json!([]),
                    "- heading \"Checkout\"\n  - iframe \"pay\"",
                    json!([{ "line": 1, "at": 0 }]),
                ),
                None if is(body, Script::FrameBox) && self.covered => json!({
                    "error": "covered by div#wall (it is on top of the frame, and would get the click)",
                    "blocked": true, "cover": "div#wall",
                }),
                None if is(body, Script::FrameBox) => json!({ "x": 100, "y": 200 }),
                Some(1) if is(body, Script::SnapshotPart) => part(
                    json!([0]),
                    "- button \"Pay\" [ref=f1:e1]\n- iframe",
                    json!([{ "line": 1, "at": 0 }]),
                ),
                Some(1) if is(body, Script::Where) => json!([0]),
                Some(1) if is(body, Script::FrameBox) => json!({ "x": 5, "y": 7 }),
                Some(2) if is(body, Script::SnapshotPart) => {
                    part(json!([0, 0]), "- textbox \"Card\" [ref=f2:e1]", json!([]))
                }
                Some(2) if is(body, Script::Where) => json!([0, 0]),
                Some(n) if n > 2 => return Err(gone(n)),
                _ => return Err(format!("unexpected call in {frame:?}")),
            })
        }
    }

    impl Page for Checkout {
        const FRAMES: bool = true;

        async fn frames(&self) -> Vec<u32> {
            vec![1, 2]
        }

        async fn call_in_frame(
            &self,
            frame: u32,
            body: &str,
            _: Option<&str>,
        ) -> Result<Value, String> {
            self.answer(Some(frame), body)
        }

        async fn call_async(&self, body: &str, _: Option<&str>) -> Result<Value, String> {
            self.answer(None, body)
        }

        async fn capture(&self, _: CaptureRequest) -> Result<Capture, String> {
            Ok(Capture {
                bitmap: Bitmap {
                    width: 0,
                    height: 0,
                    stride: 0,
                    rgba: Vec::new(),
                },
                origin: (0.0, 0.0),
                scale: 1.0,
            })
        }

        async fn input(&self, _: InputEvent) -> Result<(), String> {
            Ok(())
        }

        fn zoom(&self) -> f64 {
            1.0
        }

        fn view_size(&self) -> (f64, f64) {
            (1280.0, 800.0)
        }
    }

    fn block<F: Future>(f: F) -> F::Output {
        futures_util::FutureExt::now_or_never(Box::pin(f)).expect("no waiting in the fake")
    }

    #[test]
    fn a_snapshot_reads_every_frame_and_nests_them() {
        let page = Checkout { covered: false };
        let parts = block(parts(&page, true, 600));
        assert_eq!(parts.len(), 2);
        let top = block(js(&page, &pj::snapshot_part(None, true, 600, ""))).unwrap();
        assert_eq!(
            stitch(&top.shot.text, &top.shot.frames, &[], &parts),
            "- heading \"Checkout\"\n  - iframe \"pay\" [frame=f1]\n    - button \"Pay\" [ref=f1:e1]\n    - iframe [frame=f2]\n      - textbox \"Card\" [ref=f2:e1]"
        );
    }

    #[test]
    fn a_nested_frames_offset_adds_up_and_a_cover_is_named() {
        let page = Checkout { covered: false };
        assert_eq!(
            block(offset(&page, 2, (1.0, 1.0), true)).unwrap(),
            (105.0, 207.0)
        );
        assert_eq!(
            block(offset(&page, 1, (1.0, 1.0), true)).unwrap(),
            (100.0, 200.0)
        );
        let wall = block(offset(&Checkout { covered: true }, 2, (1.0, 1.0), true)).unwrap_err();
        assert!(wall.0.starts_with("f2: covered by div#wall"), "{}", wall.0);
        assert!(wall.0.ends_with("then try again."), "{}", wall.0);
        // A frame that has gone says so.
        assert_eq!(
            block(offset(&page, 9, (1.0, 1.0), true)).unwrap_err().0,
            gone(9)
        );
    }

    #[test]
    fn a_ref_says_its_frame() {
        assert_eq!(split("f2:e7"), Some((2, "e7")));
        assert_eq!(split("f12:e3"), Some((12, "e3")));
        assert_eq!(split("e7"), None);
        assert_eq!(split("form:e7"), None);
        assert_eq!(split("f:e7"), None);
        assert_eq!(number(" F3 ").unwrap(), 3);
        assert_eq!(number("3").unwrap_err().0, NOT_A_FRAME);
        assert_eq!(number("f").unwrap_err().0, NOT_A_FRAME);
    }

    #[test]
    fn a_frames_snapshot_goes_under_its_line() {
        // The Mac's AgentWorldTests.stitching, word for word.
        let page = "- heading \"Checkout\"\n  - iframe \"pay\"\n- button \"Help\" [ref=e1]";
        let parts = HashMap::from([
            (
                vec![0],
                Part {
                    number: 4,
                    text: "- button \"Pay now\" [ref=f4:e1]\n- iframe".into(),
                    marks: vec![FrameLine { line: 1, at: 0 }],
                },
            ),
            (
                vec![0, 0],
                Part {
                    number: 5,
                    text: "- textbox \"Card\" [ref=f5:e1]".into(),
                    marks: vec![],
                },
            ),
        ]);
        let out = stitch(page, &[FrameLine { line: 1, at: 0 }], &[], &parts);
        assert_eq!(
            out,
            "- heading \"Checkout\"\n  - iframe \"pay\" [frame=f4]\n    - button \"Pay now\" [ref=f4:e1]\n    - iframe [frame=f5]\n      - textbox \"Card\" [ref=f5:e1]\n- button \"Help\" [ref=e1]"
        );
        // A frame that never answered leaves its line as it was.
        assert_eq!(
            stitch(page, &[FrameLine { line: 1, at: 3 }], &[], &parts),
            page
        );
        // A line past the end is not one.
        assert_eq!(
            stitch(page, &[FrameLine { line: 9, at: 0 }], &[], &parts),
            page
        );
    }
}
