//! Page JavaScript ported from macOS Copper, as `include_str!` assets plus typed results.
//!
//! Every curated asset under `js/` starts with `// from Sources/Search/<path>:<line> <symbol>`
//! (the Swift literal it came from, for diffing after Mac changes) and is one
//! JavaScript function expression. Swift spliced values into its scripts; here
//! the values travel as one JSON argument object, so page text and agent input
//! are never JavaScript source (the one exception is `browser_evaluate`, whose
//! input *is* source).
//!
//! ```
//! use copper_pagejs::{page, Script};
//!
//! let call = page::snapshot(None, true, 600);
//! assert_eq!(call.script(), Script::Snapshot);
//! // Run with WebKitGTK's call_async_javascript_function(body, None, world, None):
//! let body = call.function_body();
//! assert!(body.contains(r#""limit":600"#) && body.ends_with("});"));
//! // …then decode javascriptcore::Value::to_json(0):
//! let text: String = call.decode(Some("\"- button \\\"OK\\\" [ref=e1]\"")).unwrap();
//! assert_eq!(text, "- button \"OK\" [ref=e1]");
//! ```
//!
//! The script index (file, Swift origin, kind, world) is in the crate README
//! and in [`Script::ALL`].

mod call;
pub mod canvas;
pub mod curtain;
pub mod forms;
pub mod jev;
pub mod messages;
pub mod page;
pub mod probe;
pub mod render;
mod script;
pub mod tab;
pub mod trail;

pub use call::{Call, DecodeError, UserScript};
pub use script::{AGENT_WORLD, FRAME_WORLD, Frames, Injection, Kind, Script, World};

/// `(source, world)` for a script: the raw asset and where it runs.
pub fn source(script: Script) -> (&'static str, World) {
    (script.source(), script.world())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_has_a_swift_header_and_one_function() {
        for &script in Script::ALL {
            let origin = script.origin();
            assert!(
                origin.starts_with("Sources/Search/") && origin.contains(".swift:"),
                "{}: bad header {:?}",
                script.file(),
                script.source().lines().next()
            );
            let line: u32 = origin.rsplit(':').next().unwrap().parse().unwrap();
            assert!(line > 0);
            assert!(!script.symbol().is_empty(), "{}", script.file());
            let f = script.function();
            assert!(
                f.starts_with("function () {")
                    || f.starts_with("() =>")
                    || f.starts_with("({")
                    || f.starts_with("async ({"),
                "{}: not a function expression: {}",
                script.file(),
                &f[..f.len().min(40)]
            );
            assert!(
                !f.contains("/*INTERP"),
                "{}: Swift interpolation left in",
                script.file()
            );
        }
    }

    #[test]
    fn every_js_file_is_in_the_table() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/js");
        let mut on_disk = Vec::new();
        for dir in std::fs::read_dir(root).unwrap() {
            let dir = dir.unwrap().path();
            if !dir.is_dir() || dir.ends_with("extracted") {
                continue;
            }
            for file in std::fs::read_dir(&dir).unwrap() {
                let file = file.unwrap().path();
                if file.extension().is_some_and(|e| e == "js") {
                    // Table entries use `/` whatever the host separator.
                    let rel: Vec<String> = file
                        .strip_prefix(root)
                        .unwrap()
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect();
                    on_disk.push(rel.join("/"));
                }
            }
        }
        on_disk.sort();
        let mut listed: Vec<String> = Script::ALL.iter().map(|s| s.file().to_string()).collect();
        listed.sort();
        assert_eq!(on_disk, listed);
    }

    #[test]
    fn readme_index_lists_every_script() {
        let readme = include_str!("../README.md");
        for &script in Script::ALL {
            assert!(
                readme.contains(&format!("`{}`", script.file())),
                "README index lacks {}",
                script.file()
            );
        }
    }

    #[test]
    fn calls_carry_installers_and_args() {
        let call = page::click(&page::Locator::Ref("e3".into()), false, "left");
        let body = call.function_body();
        assert!(body.starts_with("(function () {\n  if (window.__copper) return true;"));
        assert!(body.contains(r#""target":"ref:e3""#) && body.contains(r#""double":false"#));
        assert!(body.contains("\nreturn (({ target, double, button }) => window.__copper.click("));
        let expr = call.expression();
        assert!(expr.starts_with("((function () {") && expr.ends_with(")"));
        // No installer: a bare invocation.
        let body = forms::has_password().function_body();
        assert!(body.starts_with("return (() => !!(window.__officeForms"));
        // Hostile text stays data.
        let call = page::set_value(&page::Locator::Css("#q".into()), "\");alert(1);//\u{2028}");
        assert!(
            call.function_body()
                .contains(r#""text":"\");alert(1);//\u2028""#)
        );
    }

    #[test]
    fn a_pinned_call_runs_only_on_its_origin() {
        let body = forms::fill_otp("123456")
            .at("http://127.0.0.1:8795")
            .function_body();
        assert!(body.starts_with(
            "if (!(location.origin === \"http://127.0.0.1:8795\")) return null;\nreturn ("
        ));
        // The origin is data too.
        let call = forms::submit().at("x\"||1||\"");
        assert!(
            call.function_body()
                .contains(r#"location.origin === "x\"||1||\"""#)
        );
        let expr = forms::has_otp().at("https://a.test").expression();
        assert!(
            expr.starts_with("((location.origin === \"https://a.test\") ? (")
                && expr.ends_with(" : null)")
        );
        // Unpinned, nothing changes.
        assert!(forms::submit_otp().function_body().starts_with("return ("));
    }

    #[test]
    fn evaluate_splices_only_the_agents_function() {
        let call = page::evaluate("() => document.title", None);
        assert!(
            call.function_body()
                .ends_with("})({\"label\":\"\",\"token\":\"\"}, (\n() => document.title\n));")
        );
        // A plain expression and a trailing comment stay well-formed.
        let call = page::evaluate("document.title // the title", Some(("t1", "e2")));
        assert!(call.function_body().ends_with(
            "})({\"label\":\"e2\",\"token\":\"t1\"}, (\ndocument.title // the title\n));"
        ));
        // The page's own world, with nothing of Copper's installed first.
        assert_eq!(call.world(), World::Page);
        assert!(
            call.function_body()
                .starts_with("return (async ({ token, label }, f) =>")
        );
    }

    #[test]
    fn agent_scripts_run_in_coppers_world() {
        // What shares a global moves together: the helper and its calls, Jev, the trail.
        for script in [
            Script::PageHelper,
            Script::Snapshot,
            Script::SnapshotPart,
            Script::Mark,
            Script::Rect,
            Script::JevFast,
            Script::JevSettle,
            Script::JevLeaving,
            Script::TrailLayer,
            Script::TrailClear,
        ] {
            assert_eq!(
                script.world().name_in(true),
                Some(AGENT_WORLD),
                "{script:?}"
            );
            // Linux: the page's world (WebKitGTK does not keep a named world between calls).
            assert_eq!(script.world().name(), None, "{script:?}");
        }
        // The page's own: what the agent evaluates, and the console recorder it reads.
        for script in [
            Script::Element,
            Script::Console,
            Script::ConsoleEarly,
            Script::Due,
            Script::FormsRelay,
        ] {
            assert_eq!(script.world().name_in(true), None, "{script:?}");
        }
        // Every installer's calls are in its world.
        for &script in Script::ALL {
            if let Some(installer) = script.requires() {
                assert_eq!(script.world(), installer.world(), "{script:?}");
            }
        }
    }

    #[test]
    fn frame_parts_decode() {
        let part = page::snapshot_part(None, true, 200, "f2:")
            .decode(Some(
                r#"{"at":[0,1],"shot":{"text":"- iframe\n- button \"OK\" [ref=f2:e1]","frames":[{"line":0,"at":0}]}}"#,
            ))
            .unwrap();
        assert_eq!(part.at, [0, 1]);
        assert_eq!(part.shot.frames, [page::FrameLine { line: 0, at: 0 }]);
        let gone = page::frame_box(0, 1.0, 2.0, true)
            .decode(Some(
                r#"{"error":"covered by div#wall","blocked":true,"cover":"div#wall"}"#,
            ))
            .unwrap();
        assert!(matches!(
            gone,
            page::FrameBox::Missing { cover: Some(_), .. }
        ));
        let at = page::frame_box(0, 1.0, 2.0, true)
            .decode(Some(r#"{"x":10,"y":20}"#))
            .unwrap();
        assert_eq!(at, page::FrameBox::Found { x: 10.0, y: 20.0 });
    }

    #[test]
    fn user_scripts_are_statements() {
        let us = forms::relay();
        assert_eq!(us.injection, Injection::DocumentEnd);
        assert_eq!(us.frames, Frames::MainFrame);
        assert!(us.source.starts_with("(function () {") && us.source.ends_with("})({});"));
        let us = canvas::frame_reporter();
        assert_eq!(us.world, World::Isolated("CopperCanvasFrames"));
        assert_eq!(us.world.name(), Some("CopperCanvasFrames"));
        let us = curtain::style("#ad { display: none !important; }");
        assert!(
            us.source
                .ends_with(r##"({"css":"#ad { display: none !important; }"});"##)
        );
    }

    #[test]
    #[should_panic(expected = "not a user script")]
    fn a_call_is_not_a_user_script() {
        UserScript::new(Script::Snapshot, serde_json::json!({}));
    }

    #[test]
    fn decoding() {
        let rect = page::rect(&page::Locator::Ref("e1".into()), true);
        let found = rect
            .decode(Some(r#"{"x":10,"y":20,"width":30,"height":40}"#))
            .unwrap();
        let r = found.into_result(&page::Locator::Ref("e1".into())).unwrap();
        assert_eq!(r.center(), (25.0, 40.0));
        assert_eq!(r.scaled(2.0).width, 60.0);
        let missing = rect
            .decode(Some(r#"{"error":"no element for ref:e1"}"#))
            .unwrap();
        assert_eq!(
            missing
                .into_result(&page::Locator::Ref("e1".into()))
                .unwrap_err(),
            "ref:e1: no element for ref:e1. Take a fresh browser_snapshot — refs change when the page does."
        );
        // In the way: what covers it and what to do (the Mac's Page.prepare words).
        let covered = rect
            .decode(Some(r#"{"error":"covered by div#wall \"Accept\" (it is on top, and would get the click)","blocked":true,"cover":"div#wall \"Accept\""}"#))
            .unwrap();
        assert!(covered.blocked());
        assert_eq!(
            covered
                .into_result(&page::Locator::Ref("e1".into()))
                .unwrap_err(),
            "ref:e1: covered by div#wall \"Accept\" (it is on top, and would get the click). Close or dismiss what covers it first (find its button with browser_snapshot), then try again."
        );
        let hidden = rect
            .decode(Some(
                r#"{"error":"not visible (display: none)","blocked":true}"#,
            ))
            .unwrap();
        assert_eq!(
            hidden
                .into_result(&page::Locator::Ref("e1".into()))
                .unwrap_err(),
            "ref:e1: not visible (display: none). Open or scroll to whatever reveals it first, or pick another ref from a fresh browser_snapshot."
        );
        assert!(forms::fill_login("a", "b").decode(None).unwrap().is_none());
        assert!(page::snapshot(None, false, 1).decode(Some("3")).is_err());
        let check = jev::check(4).decode(Some(r#"["k", null]"#)).unwrap();
        assert_eq!(check, ("k".to_string(), None));
    }

    #[test]
    fn source_pairs() {
        let (src, world) = source(Script::PageHelper);
        assert!(src.starts_with("// from Sources/Search/Fork/MCP/Page.swift:138 Page.helper"));
        assert_eq!(world, World::Agent);
        assert_eq!(Script::PageHelper.kind(), Kind::Installer);
        assert!(Script::PerfProbe.is_async());
    }
}
