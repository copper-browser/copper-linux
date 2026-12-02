//! The tools an agent gets (Fork/MCP/Tools.swift), named and shaped like
//! Playwright MCP's. Under them is the tab the user has open, through
//! [`Host`] and [`Page`]; the page side is `copper_pagejs`.
//!
//! Elements are addressed by `ref` (from a snapshot) or a CSS `selector`.
//! Clicks and keys go in as real input ([`Page::input`]) when the view can
//! take it; otherwise the page script dispatches DOM events of the same shape.

use std::pin::pin;
use std::time::{Duration, Instant};

use copper_engine::{Bitmap, CaptureRequest, InputEvent, MouseButton, ViewRect};
use copper_pagejs::page::{self as pj, Locator, Rect};
use copper_pagejs::render::{pretty_json, render};
use copper_pagejs::{Call, trail};
use futures_util::future::{Either, select};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::agent_tabs::{fence, page_words, short};
use crate::catalogue;
use crate::drive::{looks_secret, string_list};
use crate::frames::{self, Framed};
use crate::host::{Content, HandoffAnswer, Host, Page, TabId, TabInfo};
use crate::input;
use crate::screenshot::{self, Answer, Geometry, Saved, ShotArgs, Subject};
use crate::shot;
use crate::{CallCtx, Failure, Mcp};

/// How long saving a screenshot may take before the call gives up on it.
const SAVE_LIMIT: Duration = Duration::from_secs(15);

/// A screenshot for the worker thread to finish.
struct Develop {
    bitmap: Bitmap,
    /// The picture's part of `bitmap`, in its pixels.
    src: (f64, f64, f64, f64),
    /// The picture's size, its CSS size and its scale.
    size: (u32, u32),
    css: (f64, f64),
    scale: f64,
    jpeg: bool,
    /// Where to save it, if anywhere.
    path: Option<String>,
}

/// What the worker made: the answer's image, the save, and the answer
/// image's size and scale when it is not the picture.
struct Developed {
    image: Vec<u8>,
    saved: Option<Saved>,
    view: Option<((u32, u32), f64)>,
}

/// Run a curated call in the page and decode its result.
pub(crate) async fn js<P: Page, T: DeserializeOwned>(
    page: &P,
    call: &Call<T>,
) -> Result<T, Failure> {
    let value = js_value(page, call).await?;
    call.decode_value(value)
        .map_err(|e| Failure(format!("JavaScript: {e}")))
}

/// Run a curated call and keep the raw JSON (for `Page.render`).
pub(crate) async fn js_value<P: Page, T>(page: &P, call: &Call<T>) -> Result<Value, Failure> {
    page.call_async(&call.function_body(), world(page, call))
        .await
        .map_err(Failure)
}

/// Fire-and-forget: the cosmetic trail never fails a tool.
pub(crate) async fn cosmetic<P: Page, T>(page: &P, call: &Call<T>) {
    let _ = page
        .call_async(&call.function_body(), world(page, call))
        .await;
}

/// The world a curated call runs in on this page's engine (Copper's own
/// for the agent scripts where the engine keeps one).
pub fn world<P: Page, T>(_page: &P, call: &Call<T>) -> Option<&'static str> {
    call.world().name_in(P::AGENT_WORLD)
}

/// Mask (or, `on: false`, unmask) what shows `tab`'s secrets as plain text
/// in its page, for a picture ([`crate::secrets::MASK_SCRIPT`]). Answers how
/// many things were masked; 0 when the tab holds no secret.
pub(crate) async fn mask_secrets<P: Page>(page: &P, tab: &TabId, on: bool) -> u64 {
    let held = crate::secrets::held(tab);
    if held.is_empty() {
        return 0;
    }
    let function = format!(
        "() => ({})({{ masking: {on}, secrets: {} }})",
        crate::secrets::MASK_SCRIPT,
        serde_json::to_string(&held).unwrap_or_else(|_| "[]".into())
    );
    match js_value(page, &pj::evaluate(&function, None)).await {
        Ok(v) => v
            .as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            .unwrap_or(0),
        Err(_) => 0,
    }
}

pub(crate) fn arg_str<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub(crate) fn arg_bool(args: &Map<String, Value>, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

pub(crate) fn arg_f64(args: &Map<String, Value>, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

/// A number argument: `None` when absent, else finite and within ±`limit`
/// — or a Failure that names it (`Tools.number`).
pub(crate) fn number(
    args: &Map<String, Value>,
    key: &str,
    limit: f64,
) -> Result<Option<f64>, Failure> {
    let Some(raw) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    match raw.as_f64() {
        Some(n) if n.is_finite() && n.abs() <= limit => Ok(Some(n)),
        _ => {
            let got = raw.as_str().map_or_else(|| raw.to_string(), str::to_string);
            Err(Failure(format!(
                "{key} must be a number from -{limit} to {limit}; got {got}"
            )))
        }
    }
}

/// A helper's answer as a result (`Page.act`): its failures ("no element
/// for …", "not editable: …", "no option matched …") are errors, never a
/// quiet success.
async fn act<P: Page>(page: &P, call: &Call<String>) -> Result<String, Failure> {
    let said = js(page, call).await?;
    if said.starts_with("no ") || said.starts_with("not ") {
        return Err(Failure(format!(
            "{said}. Take a fresh browser_snapshot and use a ref from it."
        )));
    }
    Ok(said)
}

fn locator(args: &Map<String, Value>) -> Result<Locator, Failure> {
    Locator::from_args(arg_str(args, "ref"), arg_str(args, "selector"))
        .ok_or_else(|| Failure::new("ref (from browser_snapshot) or selector required"))
}

/// What a page tool acts on, and the frame it is in (`Tools.Locator`): a
/// ref `f3:e7` is ref e7 in frame f3, and `frame` beside a selector names
/// the selector's frame. Where the engine reaches no frames, every ref and
/// selector is the page's, as before.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub locator: Locator,
    pub frame: Option<u32>,
}

impl Target {
    /// A ref from a snapshot, its frame split off.
    pub fn of_ref<P: Page>(reference: &str) -> Target {
        match frames::split(reference).filter(|_| P::FRAMES) {
            Some((frame, inner)) => Target {
                locator: Locator::Ref(inner.into()),
                frame: Some(frame),
            },
            None => Target {
                locator: Locator::Ref(reference.into()),
                frame: None,
            },
        }
    }

    /// `ref:e7`, or `f3 ref:e7` in a frame.
    pub fn label(&self) -> String {
        match self.frame {
            Some(frame) => format!("f{frame} {}", self.locator.script()),
            None => self.locator.script(),
        }
    }

    /// The page seen from the target's document.
    pub fn view<P: Page>(&self, page: &P) -> Framed<P> {
        Framed::new(page.clone(), self.frame)
    }
}

/// `frame` as a number (where the engine reaches frames).
fn frame_arg<P: Page>(args: &Map<String, Value>) -> Result<Option<u32>, Failure> {
    match arg_str(args, "frame").filter(|f| P::FRAMES && !f.trim().is_empty()) {
        Some(raw) => frames::number(raw).map(Some),
        None => Ok(None),
    }
}

fn target<P: Page>(args: &Map<String, Value>) -> Result<Target, Failure> {
    match locator(args)? {
        Locator::Ref(r) => Ok(Target::of_ref::<P>(&r)),
        css @ Locator::Css(_) => Ok(Target {
            locator: css,
            frame: frame_arg::<P>(args)?,
        }),
    }
}

fn button(raw: Option<&str>) -> MouseButton {
    match raw {
        Some("right") => MouseButton::Right,
        Some("middle") => MouseButton::Middle,
        _ => MouseButton::Left,
    }
}

impl<H: Host> Mcp<H> {
    /// The tab's page; every tab the host lists has one after `prepare`.
    pub(crate) fn page_of(&self, id: &TabId) -> Result<H::Page, Failure> {
        self.host
            .page(id)
            .ok_or_else(|| Failure::new("the tab has no page yet"))
    }

    /// Scroll the target into view and answer its box in view points. With
    /// `hit` (anything about to be clicked or typed into), a cookie wall or a
    /// hidden field is an error naming it, never a click that lands on
    /// something else; a cover on its way out gets three more looks.
    ///
    /// In a frame, the box is the frame's offset (each level up) away, and
    /// the frame is brought into view and must not be covered either.
    pub(crate) async fn prepare_target(
        &self,
        page: &H::Page,
        target: &Target,
        hit: bool,
    ) -> Result<Rect, Failure> {
        let view = target.view(page);
        let call = pj::rect(&target.locator, hit);
        let mut located = js(&view, &call).await?;
        for _ in 0..3 {
            if !located.blocked() {
                break;
            }
            self.host.sleep(Duration::from_millis(100)).await;
            located = js(&view, &call).await?;
        }
        let mut rect = match located.into_result(&target.locator) {
            Ok(rect) => rect,
            Err(e) if target.frame.is_some() => {
                return Err(Failure(format!("f{} {e}", target.frame.unwrap_or(0))));
            }
            Err(e) => return Err(Failure(e)),
        };
        if let Some(frame) = target.frame {
            let (ox, oy) = frames::offset(page, frame, rect.center(), hit).await?;
            rect.x += ox;
            rect.y += oy;
        }
        Ok(rect.scaled(page.zoom()))
    }

    /// The trail's outline over the element about to be acted on (CSS px).
    async fn trail_target(
        &self,
        page: &H::Page,
        rect: &Rect,
        label: Option<&str>,
        operation: &str,
    ) {
        let z = page.zoom().max(0.01);
        cosmetic(
            page,
            &trail::target(
                rect.x / z,
                rect.y / z,
                rect.width / z,
                rect.height / z,
                label.unwrap_or(""),
                operation,
            ),
        )
        .await;
    }

    /// The pointer travels to (x, y) CSS px; capped at 400 ms.
    pub(crate) async fn glide(&self, page: &H::Page, x: f64, y: f64) {
        let call = trail::glide(x, y);
        let travel = pin!(cosmetic(page, &call));
        let cap = pin!(self.host.sleep(Duration::from_millis(400)));
        match select(travel, cap).await {
            Either::Left(_) | Either::Right(_) => {}
        }
    }

    /// One tool call, with the `tab` argument pinned (`Tools.call`).
    pub async fn call_tool(
        &self,
        name: &str,
        args: &Map<String, Value>,
        ctx: &mut CallCtx,
    ) -> Result<Vec<Content>, Failure> {
        ctx.reading = crate::agent_tabs::READS.contains(&name);
        // browser_tabs reads `tab` as the tab to close or select, not to work in.
        if name != "browser_tabs"
            && let Some(named) = self.resolve(args.get("tab"), ctx)?
        {
            ctx.pinned = Some(named.id);
        }
        self.dispatch(name, args, ctx).await
    }

    async fn dispatch(
        &self,
        name: &str,
        args: &Map<String, Value>,
        ctx: &mut CallCtx,
    ) -> Result<Vec<Content>, Failure> {
        let unstaged = [
            "browser_tabs",
            "browser_close",
            "browser_resize",
            "browser_groups",
            "browser_crashes",
            "browser_vault_save",
            "browser_vault_note",
            "browser_handoff",
            catalogue::CLOUD_HISTORY,
            // Its own tabs, never the caller's.
            crate::read::NAME,
        ];
        // A named site's permissions read and write no page (`StateTools.tabless`).
        let tabless =
            name == "browser_permissions" && args.get("site").is_some_and(Value::is_string);
        if !unstaged.contains(&name)
            && !tabless
            && !catalogue::is_canvas(name)
            && !crate::state_tools::tabless(name, args)
            && !(name == "jev_run" && arg_bool(args, "newTab") == Some(true))
        {
            self.ready(ctx).await;
        }
        match name {
            "browser_tabs" => return self.tabs_tool(args, ctx).await,
            "browser_close" => {
                let tab = self.closable(ctx)?;
                let said = self.close_tab(&tab.id);
                return Ok(vec![Content::text(format!(
                    "{said} {}",
                    self.tab_list(ctx)
                ))]);
            }
            "browser_resize" => {
                let (Some(w), Some(h)) = (
                    number(args, "width", 20_000.0)?,
                    number(args, "height", 20_000.0)?,
                ) else {
                    return Err("width and height required: points, 100 to 20000".into());
                };
                if w < 100.0 || h < 100.0 {
                    return Err("width and height required: points, 100 to 20000".into());
                }
                self.host.resize_window(w, h).map_err(Failure)?;
                return Ok(vec![Content::text(format!(
                    "Window is {}×{}",
                    w as i64, h as i64
                ))]);
            }
            "browser_groups" => return Ok(vec![Content::text(self.groups_tool(args, ctx)?)]),
            crate::read::NAME => return self.read_tool(args, ctx).await,
            "jev_run" | "jev_step" | "jev_observe" | "jev_extract" => {
                return self.jev_tool(name, args, ctx).await;
            }
            n if catalogue::is_canvas(n) => {
                if n == "canvas_apply"
                    && args
                        .get("ops")
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty)
                {
                    return Err(Failure(format!(
                        "ops (a non-empty array) required. {}",
                        catalogue::OPS_GUIDE
                    )));
                }
                let mut content = self.host.canvas(n, args).await.map_err(Failure)?;
                // The op shapes once per caller, before its first write (`CanvasTools`).
                if n == "canvas_read" && self.state.borrow_mut().guided.insert(ctx.who.key.clone())
                {
                    content.push(Content::text(catalogue::OPS_GUIDE));
                }
                return Ok(content);
            }
            "browser_crashes" => {
                return Ok(vec![Content::Text(
                    self.host.crashes(args).map_err(Failure)?,
                )]);
            }
            catalogue::CLOUD_HISTORY => {
                return self.host.cloud_history_delete(args).await.map_err(Failure);
            }
            n if crate::state_tools::NAMES.contains(&n) => {
                return self.state_tool(n, args, ctx).await;
            }
            // Needs no tab: it writes to the vault, never to a page (BitwardenSave.swift).
            "browser_vault_save" | "browser_vault_note" => {
                let op = if name == "browser_vault_note" {
                    "note"
                } else {
                    "save"
                };
                let result = self.host.vault_write(op, args).await;
                if result["ok"].as_bool() != Some(true) {
                    let said = result["error"].as_str().unwrap_or("Bitwarden did not save");
                    return Err(Failure(said.to_string()));
                }
                return Ok(vec![Content::Text(sorted_compact(&result))]);
            }
            "browser_handoff" => return self.handoff_tool(args, ctx).await,
            _ if tabless => return self.permissions(args, None),
            _ => {}
        }

        let tab = self.current(ctx)?;
        let id = tab.id.clone();
        let page = self.page_of(&id)?;
        let real = page.can_post_input();

        match name {
            "browser_sign_in" | "browser_autofill" => {
                let result = if name == "browser_sign_in" {
                    self.host.sign_in(&id, args).await
                } else {
                    self.host.autofill(&id, args).await
                }
                .map_err(Failure)?;
                Ok(vec![Content::Text(sorted_compact(&result))])
            }
            "browser_perf_probe" => {
                let (seconds, top, format) = copper_pagejs::probe::clamp(
                    arg_f64(args, "seconds"),
                    arg_f64(args, "top"),
                    arg_str(args, "format") == Some("json"),
                );
                let call = copper_pagejs::probe::perf(seconds, top, format);
                let run = pin!(js_value(&page, &call));
                let cap = pin!(self.host.sleep(Duration::from_secs_f64(seconds + 5.0)));
                let value = match select(run, cap).await {
                    Either::Left((value, _)) => value?,
                    Either::Right(_) => return Err("performance probe timed out".into()),
                };
                if format == "json" {
                    return Ok(vec![Content::Text(render(Some(&value)))]);
                }
                let Some(text) = value.as_str() else {
                    return Err("performance probe returned no text".into());
                };
                Ok(vec![Content::Text(format!(
                    "{}{text}",
                    self.host.processes_line(&id)
                ))])
            }
            "browser_navigate" => {
                let raw = arg_str(args, "url").ok_or("url required")?;
                let url = copper_core::url_from_typed(raw).ok_or_else(|| {
                    Failure(format!(
                        "not an address: {raw} — pass a full URL such as https://example.com/page"
                    ))
                })?;
                self.host.navigate(&id, url.as_str());
                self.settle(&id, Duration::from_secs(15)).await;
                Ok(vec![Content::Text(self.page_line(&id))])
            }
            "browser_navigate_back" => {
                if !self.host.go_back(&id) {
                    return Err(Failure(format!(
                        "No page to go back to: this tab's history starts here. Use browser_navigate with the address you want. {}",
                        self.page_line(&id)
                    )));
                }
                self.settle(&id, Duration::from_secs(15)).await;
                Ok(vec![Content::Text(self.page_line(&id))])
            }
            "browser_navigate_forward" => {
                if !self.host.go_forward(&id) {
                    return Err(Failure(format!(
                        "No page to go forward to: this is the newest page in the tab's history. Use browser_navigate with the address you want. {}",
                        self.page_line(&id)
                    )));
                }
                self.settle(&id, Duration::from_secs(15)).await;
                Ok(vec![Content::Text(self.page_line(&id))])
            }
            "browser_snapshot" => {
                let interactive = arg_bool(args, "interactive").unwrap_or(false);
                let limit = arg_f64(args, "limit").map_or(600, |l| l.max(0.0) as u32);
                let selector = arg_str(args, "selector");
                let text = match frame_arg::<H::Page>(args)? {
                    // One frame alone, in full.
                    Some(frame) => {
                        let view = Framed::new(page.clone(), Some(frame));
                        let read =
                            pj::snapshot_part(selector, interactive, limit, &format!("f{frame}:"));
                        let part = js(&view, &read).await?;
                        frames::stitch(
                            &part.shot.text,
                            &part.shot.frames,
                            &part.at,
                            &frames::parts(&page, interactive, limit).await,
                        )
                    }
                    None if H::Page::FRAMES => {
                        let read = pj::snapshot_part(selector, interactive, limit, "");
                        let (top, parts) = futures_util::future::join(
                            js(&page, &read),
                            frames::parts(&page, interactive, limit),
                        )
                        .await;
                        let top = top.map_err(|_| Failure::new("snapshot gave nothing"))?;
                        frames::stitch(&top.shot.text, &top.shot.frames, &[], &parts)
                    }
                    None => js(&page, &pj::snapshot(selector, interactive, limit))
                        .await
                        .map_err(|_| Failure::new("snapshot gave nothing"))?,
                };
                Ok(vec![Content::Text(format!(
                    "{}\n\n{}",
                    self.page_line(&id),
                    fence(&text)
                ))])
            }
            "browser_click" => {
                let target = target::<H::Page>(args)?;
                let rect = self.prepare_target(&page, &target, true).await?;
                let double = arg_bool(args, "doubleClick").unwrap_or(false);
                let button_name = arg_str(args, "button").unwrap_or("left");
                let mods = input::modifiers(&string_list(args.get("modifiers")));
                let element = arg_str(args, "element");
                self.trail_target(&page, &rect, element, "CLICK").await;
                let z = page.zoom().max(0.01);
                let (cx, cy) = rect.center();
                self.glide(&page, cx / z, cy / z).await;
                cosmetic(&page, &trail::click(cx / z, cy / z)).await;
                let (at, mark) = (Instant::now(), self.net_mark(&id).await);
                if real {
                    page.input(InputEvent::Click {
                        x: cx / z,
                        y: cy / z,
                        button: button(Some(button_name)),
                        count: if double { 2 } else { 1 },
                        modifiers: mods,
                    })
                    .await
                    .map_err(Failure)?;
                } else {
                    js(
                        &target.view(&page),
                        &pj::click(&target.locator, double, button_name),
                    )
                    .await?;
                }
                self.late(&id, at, mark).await;
                self.settle(&id, Duration::from_secs(3)).await;
                Ok(vec![Content::Text(format!(
                    "Clicked {}. {}",
                    element.map_or_else(|| target.label(), str::to_string),
                    self.page_line(&id)
                ))])
            }
            "browser_mouse_click_xy" => {
                // Playwright's vision tool: a point, not an element — for canvases and maps.
                let (Some(x), Some(y)) =
                    (number(args, "x", 100_000.0)?, number(args, "y", 100_000.0)?)
                else {
                    return Err(Failure::new(
                        "x and y required: CSS pixels from the viewport's top-left, as in browser_take_screenshot",
                    ));
                };
                let hit = js(&page, &pj::element_at(x, y)).await?;
                if hit.is_empty() {
                    return Err(Failure(format!(
                        "({}, {}) is outside the page's viewport. Use coordinates from browser_take_screenshot, or browser_scroll first.",
                        x as i64, y as i64
                    )));
                }
                let z = page.zoom().max(0.01);
                let mark = Rect {
                    x: x * z - 6.0,
                    y: y * z - 6.0,
                    width: 12.0,
                    height: 12.0,
                };
                self.trail_target(&page, &mark, arg_str(args, "element"), "CLICK")
                    .await;
                self.glide(&page, x, y).await;
                cosmetic(&page, &trail::click(x, y)).await;
                if real {
                    page.input(InputEvent::Click {
                        x,
                        y,
                        button: button(arg_str(args, "button")),
                        count: if arg_bool(args, "doubleClick") == Some(true) {
                            2
                        } else {
                            1
                        },
                        modifiers: copper_engine::Modifiers::NONE,
                    })
                    .await
                    .map_err(Failure)?;
                } else {
                    js(&page, &pj::click_at(x, y)).await?;
                }
                self.settle(&id, Duration::from_secs(3)).await;
                Ok(vec![Content::Text(format!(
                    "Clicked ({}, {}) on the page's {}. {}",
                    x as i64,
                    y as i64,
                    page_words(&hit),
                    self.page_line(&id)
                ))])
            }
            "browser_hover" => {
                let target = target::<H::Page>(args)?;
                let rect = self.prepare_target(&page, &target, true).await?;
                let element = arg_str(args, "element");
                self.trail_target(&page, &rect, element, "HOVER").await;
                let z = page.zoom().max(0.01);
                let (cx, cy) = rect.center();
                self.glide(&page, cx / z, cy / z).await;
                if real {
                    page.input(InputEvent::Move {
                        x: cx / z,
                        y: cy / z,
                        modifiers: copper_engine::Modifiers::NONE,
                    })
                    .await
                    .map_err(Failure)?;
                } else {
                    js(&target.view(&page), &pj::hover(&target.locator)).await?;
                }
                Ok(vec![Content::Text(format!(
                    "Hovering {}",
                    element.map_or_else(|| target.label(), str::to_string)
                ))])
            }
            "browser_type" => {
                let target = target::<H::Page>(args)?;
                let view = target.view(&page);
                let text = arg_str(args, "text").ok_or("text required")?;
                let submit = arg_bool(args, "submit").unwrap_or(false);
                let slowly = arg_bool(args, "slowly").unwrap_or(false);
                let element = arg_str(args, "element");
                let rect = self.prepare_target(&page, &target, true).await?;
                self.trail_target(&page, &rect, element, "TYPE_TEXT").await;
                let z = page.zoom().max(0.01);
                let (cx, cy) = rect.center();
                self.glide(&page, cx / z, cy / z).await;
                cosmetic(&page, &trail::click(cx / z, cy / z)).await;
                if real {
                    page.input(InputEvent::click(cx / z, cy / z))
                        .await
                        .map_err(Failure)?;
                    self.host.sleep(Duration::from_millis(60)).await;
                    act(&view, &pj::focus(&target.locator)).await?;
                    if slowly {
                        page.input(InputEvent::Type(text.to_string()))
                            .await
                            .map_err(Failure)?;
                    } else {
                        act(&view, &pj::set_value(&target.locator, text)).await?;
                    }
                } else {
                    act(&view, &pj::set_value(&target.locator, text)).await?;
                }
                let label = format!("{} {}", element.unwrap_or(""), target.label());
                let shown = if looks_secret(&label) {
                    "•••"
                } else {
                    text
                };
                cosmetic(&page, &trail::typed(cx / z, cy / z, shown)).await;
                if submit {
                    if real {
                        page.input(input::key("Enter", copper_engine::Modifiers::NONE))
                            .await
                            .map_err(Failure)?;
                    } else {
                        js(&view, &pj::submit(&target.locator)).await?;
                    }
                    self.settle(&id, Duration::from_secs(3)).await;
                }
                Ok(vec![Content::Text(format!(
                    "Typed into {}{}. {}",
                    element.map_or_else(|| target.label(), str::to_string),
                    if submit { " and submitted" } else { "" },
                    self.page_line(&id)
                ))])
            }
            "browser_fill_form" => {
                let fields = args
                    .get("fields")
                    .and_then(Value::as_array)
                    .ok_or("fields required")?;
                let mut lines = Vec::new();
                let mut failed = 0;
                let none = Map::new();
                for field in fields {
                    let field = field.as_object().unwrap_or(&none);
                    let name = arg_str(field, "name");
                    let Some(reference) = arg_str(field, "ref").filter(|r| !r.is_empty()) else {
                        failed += 1;
                        lines.push(format!(
                            "{}: not filled — no ref (take one from browser_snapshot)",
                            name.unwrap_or("a field")
                        ));
                        continue;
                    };
                    let value = arg_str(field, "value").unwrap_or("");
                    let kind = arg_str(field, "type").unwrap_or("textbox");
                    let said = render(Some(
                        &js_value(&page, &pj::fill(reference, kind, value)).await?,
                    ));
                    if said.starts_with("no ") || said.starts_with("not ") {
                        failed += 1;
                    }
                    lines.push(format!("{}: {said}", name.unwrap_or(reference)));
                }
                // Every field is tried; any that wasn't filled makes the call an error.
                if failed > 0 {
                    return Err(Failure(format!(
                        "{failed} of {} fields not filled. Take a fresh browser_snapshot and retry those.\n{}",
                        fields.len(),
                        lines.join("\n")
                    )));
                }
                Ok(vec![Content::Text(lines.join("\n"))])
            }
            "browser_press_key" => {
                let key = arg_str(args, "key").filter(|k| !k.is_empty()).ok_or(
                    "key required: a key name such as Enter, Tab, Escape, ArrowDown, or one character",
                )?;
                if !input::known(key) {
                    return Err(Failure(format!(
                        "Unknown key \"{key}\". Use a key name ({}), one character, or a combination such as Shift+Tab or Meta+a. To type text, use browser_type.",
                        input::KEY_NAMES
                    )));
                }
                let mods = input::modifiers(&string_list(args.get("modifiers")));
                if real {
                    page.input(input::key(key, mods)).await.map_err(Failure)?;
                } else {
                    js(&page, &pj::key(key)).await?;
                }
                self.settle(&id, Duration::from_secs(2)).await;
                Ok(vec![Content::Text(format!(
                    "Pressed {key}. {}",
                    self.page_line(&id)
                ))])
            }
            "browser_select_option" => {
                let target = target::<H::Page>(args)?;
                let values = string_list(args.get("values"));
                Ok(vec![Content::Text(
                    act(&target.view(&page), &pj::select(&target.locator, &values)).await?,
                )])
            }
            "browser_drag" => {
                let (Some(a), Some(b)) = (arg_str(args, "startRef"), arg_str(args, "endRef"))
                else {
                    return Err("startRef and endRef".into());
                };
                let from = self
                    .prepare_target(&page, &Target::of_ref::<H::Page>(a), true)
                    .await?;
                let to = self
                    .prepare_target(&page, &Target::of_ref::<H::Page>(b), true)
                    .await?;
                self.trail_target(&page, &from, arg_str(args, "startElement"), "DRAG")
                    .await;
                let z = page.zoom().max(0.01);
                let (fx, fy) = from.center();
                let (tx, ty) = to.center();
                cosmetic(&page, &trail::click(fx / z, fy / z)).await;
                self.glide(&page, tx / z, ty / z).await;
                cosmetic(&page, &trail::click(tx / z, ty / z)).await;
                if real {
                    page.input(InputEvent::Drag {
                        from_x: fx / z,
                        from_y: fy / z,
                        to_x: tx / z,
                        to_y: ty / z,
                        modifiers: copper_engine::Modifiers::NONE,
                    })
                    .await
                    .map_err(Failure)?;
                } else {
                    js(&page, &pj::drag(a, b)).await?;
                }
                Ok(vec![Content::Text(format!("Dragged {a} to {b}"))])
            }
            "browser_take_screenshot" => self.screenshot(&page, &id, args).await,
            "browser_evaluate" => {
                let function = arg_str(args, "function").ok_or("function required")?;
                let reference = arg_str(args, "ref").filter(|r| !r.is_empty());
                // The page's world has no refs: the element is marked in
                // Copper's, in its frame, and the function runs there.
                let (view, token) = match reference {
                    Some(r) => {
                        let target = Target::of_ref::<H::Page>(r);
                        let view = target.view(&page);
                        let token = uuid::Uuid::new_v4().simple().to_string();
                        let inner = match &target.locator {
                            Locator::Ref(inner) => inner.clone(),
                            Locator::Css(_) => r.to_string(),
                        };
                        if !js(&view, &pj::mark(&inner, &token)).await? {
                            return Err(Failure(format!(
                                "{r} is not on the page any more; take a fresh browser_snapshot"
                            )));
                        }
                        (view, Some(token))
                    }
                    None => (Framed::new(page.clone(), frame_arg::<H::Page>(args)?), None),
                };
                let call = pj::evaluate(function, token.as_deref().zip(reference));
                let run = pin!(js_value(&view, &call));
                let cap = pin!(self.host.sleep(Duration::from_secs(30)));
                match select(run, cap).await {
                    Either::Left((Ok(value), _)) => Ok(vec![Content::Text(render(Some(&value)))]),
                    Either::Left((Err(Failure(text)), _)) if text.contains("SyntaxError") => Err(Failure(format!(
                        "{text}. The function did not parse: pass one arrow function such as () => document.title, or a plain expression."
                    ))),
                    Either::Left((Err(e), _)) => Err(e),
                    Either::Right(_) => Err("No answer after 30 s: the function's Promise never settled, or the page is busy. Return sooner, or poll with browser_wait_for.".into()),
                }
            }
            "browser_wait_for" => {
                let seconds = arg_f64(args, "time");
                let text = arg_str(args, "text");
                let gone = arg_str(args, "textGone");
                if seconds.is_none() && text.is_none() && gone.is_none() {
                    return Err("Nothing to wait for: pass text (to appear), textGone (to disappear) or time (seconds).".into());
                }
                if let Some(seconds) = seconds {
                    if !(0.0..=30.0).contains(&seconds) {
                        return Err(Failure(format!(
                            "time must be a number of seconds, 0 or more (at most 30); got {seconds}"
                        )));
                    }
                    self.host.sleep(Duration::from_secs_f64(seconds)).await;
                }
                let deadline = Instant::now() + Duration::from_secs(15);
                for (needle, wanted) in [(text, true), (gone, false)] {
                    let Some(needle) = needle else { continue };
                    // Read failures count as "not yet": the page may be between documents.
                    while js(&page, &pj::has_text(needle)).await.ok().flatten() != Some(wanted) {
                        if Instant::now() >= deadline {
                            return Err(Failure(if wanted {
                                format!(
                                    "Timed out after 15 s: \"{needle}\" never appeared. Take a browser_snapshot to see what the page shows instead, or call browser_wait_for again if it is still working. {}",
                                    self.page_line(&id)
                                )
                            } else {
                                format!(
                                    "Timed out after 15 s: \"{needle}\" is still on the page. Take a browser_snapshot to see why, or call browser_wait_for again. {}",
                                    self.page_line(&id)
                                )
                            }));
                        }
                        self.host.sleep(Duration::from_millis(150)).await;
                    }
                }
                Ok(vec![Content::Text(self.page_line(&id))])
            }
            "browser_scroll" => {
                let dy = number(args, "deltaY", 1_000_000.0)?;
                let dx = number(args, "deltaX", 1_000_000.0)?.unwrap_or(0.0);
                if let (Some(reference), None) = (arg_str(args, "ref"), dy) {
                    self.prepare_target(&page, &Target::of_ref::<H::Page>(reference), false)
                        .await?;
                    return Ok(vec![Content::Text(format!(
                        "Scrolled {reference} into view"
                    ))]);
                }
                let y = dy.unwrap_or_else(|| page.view_size().1 * 0.85);
                cosmetic(&page, &trail::scroll(y)).await;
                act(&page, &pj::scroll(arg_str(args, "ref"), dx, y)).await?;
                self.host.sleep(Duration::from_millis(120)).await;
                Ok(vec![Content::Text(format!(
                    "Scrolled by {},{}. {}",
                    dx as i64,
                    y as i64,
                    self.page_line(&id)
                ))])
            }
            "browser_get_text" => {
                // An element, or a frame's (or the page's) whole text.
                let (view, locator) = match target::<H::Page>(args) {
                    Ok(target) => (target.view(&page), Some(target.locator)),
                    Err(_) => (Framed::new(page.clone(), frame_arg::<H::Page>(args)?), None),
                };
                let result = js_value(&view, &pj::text(locator.as_ref())).await?;
                Ok(vec![Content::Text(fence(&render(Some(&result))))])
            }
            "browser_console_messages" => {
                let result = js_value(&page, &pj::console()).await?;
                Ok(vec![Content::Text(fence(&render(Some(&result))))])
            }
            "browser_downloads" => {
                let wait = arg_f64(args, "wait").unwrap_or(0.0).clamp(0.0, 60.0);
                let deadline = Instant::now() + Duration::from_secs_f64(wait);
                let mut mine = self.host.tab_downloads(&id);
                while mine.running() && Instant::now() < deadline {
                    self.host.sleep(Duration::from_millis(200)).await;
                    mine = self.host.tab_downloads(&id);
                }
                Ok(vec![Content::Text(mine.answer())])
            }
            "browser_find" => {
                let text = arg_str(args, "text").ok_or("text required")?;
                let result = js_value(&page, &pj::find_text(text)).await?;
                Ok(vec![Content::Text(fence(&render(Some(&result))))])
            }
            "browser_handle_dialog" => {
                let accept = arg_bool(args, "accept").ok_or("accept (true or false) required")?;
                Ok(vec![Content::Text(self.handle_dialog(
                    &id,
                    accept,
                    arg_str(args, "promptText"),
                ))])
            }
            n if crate::page_tools::NAMES.contains(&n) => self.page_tool(n, args, &id, &page).await,
            _ => Err(Failure(format!(
                "Unknown tool {name}. Call tools/list for the tools there are."
            ))),
        }
    }

    /// `browser_take_screenshot`: an element, a region, the viewport or
    /// the whole page, at 1x to 4x, maybe saved. `screenshot.rs` has the
    /// rules (all in CSS pixels); the engine paints (`PageView::capture`,
    /// in view pixels: CSS times the zoom); a worker thread crops, scales,
    /// encodes and saves.
    async fn screenshot(
        &self,
        page: &H::Page,
        id: &TabId,
        args: &Map<String, Value>,
    ) -> Result<Vec<Content>, Failure> {
        let ask = ShotArgs::parse(args, H::Page::FRAMES).map_err(Failure)?;
        if ask.viewport.is_none() && ask.dark.is_none() {
            return self.shoot(page, id, args, &ask, None).await;
        }
        // `copper shot --size/--scheme` (Mac Copper#203): the page laid out
        // at that viewport and seeing that scheme for this picture alone,
        // then put back as it was, its scroll too.
        let zoom = page.zoom().max(0.01);
        let view = ask
            .viewport
            .map(|(w, h)| ((w * zoom).round(), (h * zoom).round()));
        let scrolled = js(page, &copper_pagejs::page::metrics()).await.ok();
        page.pose(view, ask.dark).await.map_err(Failure)?;
        if let Some(dark) = ask.dark {
            // Until the page's media queries say so (a second at most).
            for _ in 0..50 {
                if js(page, &copper_pagejs::page::dark()).await.ok() == Some(dark) {
                    break;
                }
                self.host.sleep(Duration::from_millis(20)).await;
            }
        }
        let shot = self.shoot(page, id, args, &ask, view).await;
        let _ = page.pose(None, None).await;
        if let Some(at) = scrolled {
            let _ = js(page, &copper_pagejs::tab::scroll_to(at.x, at.y)).await;
        }
        shot
    }

    /// [`Self::screenshot`] with the view as it is, or held at `view` (DIPs).
    async fn shoot(
        &self,
        page: &H::Page,
        id: &TabId,
        args: &Map<String, Value>,
        ask: &ShotArgs,
        view: Option<(f64, f64)>,
    ) -> Result<Vec<Content>, Failure> {
        let zoom = page.zoom().max(0.01);
        let target = match &ask.subject {
            Subject::Ref(r) => Some(Target::of_ref::<H::Page>(r)),
            Subject::Selector(css) => Some(Target {
                locator: Locator::Css(css.clone()),
                frame: frame_arg::<H::Page>(args)?,
            }),
            Subject::Page | Subject::Region(_) => None,
        };
        let element = match &target {
            Some(target) => {
                let r = self.prepare_target(page, target, false).await?;
                Some(ViewRect::new(
                    r.x / zoom,
                    r.y / zoom,
                    r.width / zoom,
                    r.height / zoom,
                ))
            }
            None => None,
        };
        let (vw, vh) = view.unwrap_or_else(|| page.view_size());
        let viewport = (vw / zoom, vh / zoom);
        // The page's size and scroll: for an element and anything fullPage.
        let metrics = if element.is_some() || ask.full_page {
            Some(
                js(page, &pj::metrics())
                    .await
                    .map_err(|_| Failure::new("couldn't measure the page"))?,
            )
        } else {
            None
        };
        let geometry = Geometry {
            viewport,
            document: metrics.map_or(viewport, |m| (m.width, m.height)),
            scroll: metrics.map_or((0.0, 0.0), |m| (m.x, m.y)),
        };
        let label = target.as_ref().map(Target::label).unwrap_or_default();
        let plan = screenshot::plan(ask, &geometry, element, &label).map_err(Failure)?;
        let first = screenshot::fit(plan.rect.width, plan.rect.height, ask.scale);
        // Secret redaction: a picture can't be scrubbed after it is taken, so
        // what shows a secret Copper filled is masked for the capture.
        let masked = mask_secrets(page, id, true).await;
        let captured = page
            .capture(CaptureRequest {
                area: plan.area(zoom),
                scale: first.scale / zoom,
            })
            .await;
        if masked > 0 {
            mask_secrets(page, id, false).await;
        }
        let captured = captured.map_err(Failure)?;
        // Picture pixels per CSS pixel the engine painted at.
        let mut painted = captured.scale * zoom;
        if !(painted.is_finite() && painted > 0.0) || captured.bitmap.width == 0 {
            return Err("the page gave an empty picture".into());
        }
        // A scale read off a picture's whole pixels is off by up to one
        // pixel across it: within that, it is the scale asked for (else a
        // tall picture comes out a few pixels short).
        let across = f64::from(captured.bitmap.width) / painted;
        if (painted - first.scale).abs() * across <= 1.0 {
            painted = first.scale;
        }
        // What was painted, in CSS pixels (and the pixel rounding may have
        // taken off its far edges); the picture is what of the plan it
        // holds (all of it, unless the page changed meanwhile).
        let extent = ViewRect::new(
            captured.origin.0 / zoom,
            captured.origin.1 / zoom,
            (f64::from(captured.bitmap.width) + 1.0) / painted,
            (f64::from(captured.bitmap.height) + 1.0) / painted,
        );
        let rect = screenshot::intersect(plan.rect, extent)
            .ok_or_else(|| Failure::new("the page gave an empty picture"))?;
        let fit = screenshot::fit(rect.width, rect.height, first.scale);
        let lowered = (fit.scale < ask.scale).then(|| {
            let limit = first.lowered.or(fit.lowered);
            (ask.scale, limit.unwrap_or(screenshot::Limit::Side))
        });
        let upscaled = (painted < fit.scale * 0.995).then_some(painted);
        let src = (
            (rect.x - extent.x) * painted,
            (rect.y - extent.y) * painted,
            rect.width * painted,
            rect.height * painted,
        );
        let developed = self
            .develop(Develop {
                bitmap: captured.bitmap,
                src,
                size: fit.size,
                css: (rect.width, rect.height),
                scale: fit.scale,
                jpeg: ask.jpeg,
                path: ask.filename.clone(),
            })
            .await?;
        let answer = Answer {
            size: fit.size,
            format: ask.format(),
            scale: fit.scale,
            subject: ask.subject.words(ask.full_page),
            saved: developed.saved,
            lowered,
            upscaled,
            view: developed.view,
        };
        Ok(vec![
            Content::Image {
                data: developed.image,
                mime: ask.mime().into(),
            },
            Content::Text(answer.text(&self.page_line(id))),
        ])
    }

    /// Crop, scale, encode and save the picture on a worker thread, and
    /// make the answer's own image ([`screenshot::view_fit`]: scale 1 when
    /// the HD picture went to a file, at most 8000 px a side). The save is
    /// bounded like the Mac's (`OffMainWrite`): a folder that hangs (a
    /// network or removable volume) fails the call after [`SAVE_LIMIT`]
    /// instead of holding up every other call.
    async fn develop(&self, job: Develop) -> Result<Developed, Failure> {
        let (encoded_tx, encoded_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Result<Developed, String>>();
        let path = job.path.clone();
        std::thread::Builder::new()
            .name("copper-screenshot".into())
            .spawn(move || {
                let encode = |size: (u32, u32)| {
                    let picture = shot::resample(&job.bitmap, job.src, size);
                    if job.jpeg {
                        shot::encode_jpeg(&picture)
                    } else {
                        shot::encode_png(&picture)
                    }
                };
                let full = match encode(job.size) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        let _ = encoded_tx.send(Err(e));
                        return;
                    }
                };
                let _ = encoded_tx.send(Ok(()));
                let saved = job
                    .path
                    .as_deref()
                    .map(|to| screenshot::save(&full, to, job.jpeg));
                let to_file = matches!(saved, Some(Saved::To(_)));
                let (scale, size) = screenshot::view_fit(job.css.0, job.css.1, job.scale, to_file);
                let done = if size == job.size {
                    Ok(Developed {
                        image: full,
                        saved,
                        view: None,
                    })
                } else {
                    encode(size).map(|image| Developed {
                        image,
                        saved,
                        view: Some((size, scale)),
                    })
                };
                let _ = done_tx.send(done);
            })
            .map_err(|e| Failure(format!("couldn't make the picture: {e}")))?;
        encoded_rx
            .await
            .map_err(|_| Failure::new("couldn't make the picture"))?
            .map_err(|e| Failure(format!("couldn't encode the picture: {e}")))?;
        let done = match path {
            None => done_rx.await,
            Some(path) => {
                let wait = pin!(done_rx);
                let cap = pin!(self.host.sleep(SAVE_LIMIT));
                match select(wait, cap).await {
                    Either::Left((done, _)) => done,
                    Either::Right(_) => {
                        return Err(Failure(format!(
                            "couldn't write {path} within {} s — the folder isn't answering (a network or removable volume?); try a path under /tmp or your home folder",
                            SAVE_LIMIT.as_secs()
                        )));
                    }
                }
            }
        };
        done.map_err(|_| Failure::new("couldn't make the picture"))?
            .map_err(|e| Failure(format!("couldn't encode the picture: {e}")))
    }

    async fn tabs_tool(
        &self,
        args: &Map<String, Value>,
        ctx: &mut CallCtx,
    ) -> Result<Vec<Content>, Failure> {
        let action = arg_str(args, "action").unwrap_or("list");
        let focus = arg_bool(args, "focus").unwrap_or(false);
        let pane = ctx.who.key == "pane";
        let pick = |or_screen: bool| -> Result<TabInfo, Failure> {
            let named = args.get("tab").or_else(|| args.get("index"));
            if let Some(tab) = self.resolve(named, ctx)? {
                return Ok(tab);
            }
            if or_screen
                && let Some(active) = self.host.active_tab().and_then(|id| self.host.tab(&id))
            {
                return Ok(active);
            }
            self.target(ctx).ok_or_else(|| self.missing(ctx))
        };
        match action {
            "list" => Ok(vec![Content::Text(self.tab_list(ctx))]),
            "new" => {
                let raw = arg_str(args, "url").filter(|u| !u.is_empty());
                let url = match raw {
                    Some(r) => copper_core::url_from_typed(r)
                        .map(|u| u.to_string())
                        .ok_or_else(|| Failure(format!("not an address: {r}")))?,
                    None => "about:blank".to_string(),
                };
                let id = self.host.open_tab(&url, focus || pane);
                self.bind(&id, ctx);
                self.prepare(&id);
                if raw.is_some() {
                    self.settle(&id, Duration::from_secs(15)).await;
                }
                let note = if focus || pane {
                    "Opened and shown to the user."
                } else {
                    "Opened in the background — the user's tab did not change; your calls now land on it."
                };
                Ok(vec![Content::Text(format!(
                    "{note} {{tab {}}}\n{}\n\n{}",
                    short(&id),
                    self.page_line(&id),
                    self.tab_list(ctx)
                ))])
            }
            "close" => {
                let named = args.get("tab").or_else(|| args.get("index"));
                let tab = match self.resolve(named, ctx)? {
                    Some(tab) => tab,
                    None => self.closable(ctx)?,
                };
                let said = self.close_tab(&tab.id);
                Ok(vec![Content::text(format!(
                    "{said} {}",
                    self.tab_list(ctx)
                ))])
            }
            "select" => {
                let tab = pick(true)?;
                self.bind(&tab.id, ctx);
                if focus || pane {
                    self.host.show_tab(&tab.id);
                } else {
                    self.prepare(&tab.id);
                }
                let note = if focus || pane {
                    "Selected and shown to the user."
                } else {
                    "Selected — your calls now land on this tab; the user's view did not change."
                };
                Ok(vec![Content::Text(format!(
                    "{note} {{tab {}}}\n{}",
                    short(&tab.id),
                    self.tab_list(ctx)
                ))])
            }
            _ => Err("action must be list, new, close or select".into()),
        }
    }

    /// `browser_handoff` (`Handoff.call`): hand the tab to the person for a
    /// step only they should do, and wait for Done, Not now or the timeout.
    async fn handoff_tool(
        &self,
        args: &Map<String, Value>,
        ctx: &CallCtx,
    ) -> Result<Vec<Content>, Failure> {
        // Not `current`: the tab is not staged or touched, only named in the bar.
        let tab = self.target(ctx).ok_or("no active tab")?;
        let said = ["message", "reason"]
            .iter()
            .filter_map(|k| arg_str(args, k).map(str::trim))
            .find(|s| !s.is_empty())
            .unwrap_or("Finish this step yourself");
        let seconds = arg_f64(args, "timeout").unwrap_or(15.0);
        if !(seconds.is_finite() && seconds > 0.0) {
            return Err("timeout must be a number of seconds, more than 0 (at most 600)".into());
        }
        let seconds = seconds.min(600.0);
        let agent = Some(ctx.who.agent.trim())
            .filter(|a| !a.is_empty())
            .unwrap_or("An agent");
        let answer = self
            .host
            .handoff(&tab.id, agent, said, Duration::from_secs_f64(seconds))
            .await
            .map_err(Failure)?;
        let page = self.page_line(&tab.id);
        match answer {
            Some(HandoffAnswer::Done) => Ok(vec![Content::Text(format!(
                "The user says it is done. Take a fresh browser_snapshot before going on. {page}"
            ))]),
            Some(HandoffAnswer::NotNow) => Err(Failure(format!(
                "The user said not now. Leave this step undone and tell them in your reply. {page}"
            ))),
            None => Ok(vec![Content::Text(format!(
                "No answer yet after {} s; the bar is still up for the user. Call browser_handoff again to keep waiting (timeout up to 600), or go on without this step. {page}",
                seconds as i64
            ))]),
        }
    }

    fn groups_tool(&self, args: &Map<String, Value>, ctx: &CallCtx) -> Result<String, Failure> {
        let tab = || {
            self.target(ctx)
                .ok_or_else(|| Failure::new("no active tab"))
        };
        match arg_str(args, "action").unwrap_or("list") {
            "assign" => {
                let name = arg_str(args, "group").filter(|n| !n.is_empty()).ok_or(
                    "group (a name) is required for assign; browser_groups list shows the ones there are",
                )?;
                self.host.group_assign(&tab()?.id, name);
                Ok(format!("Grouped into {name}"))
            }
            "remove" => {
                let tab = tab()?;
                if tab.group.is_none() {
                    return Err(
                        "This tab is in no group. browser_groups list shows the groups".into(),
                    );
                }
                self.host.group_remove(&tab.id);
                Ok("Removed from its group".into())
            }
            "list" => {
                let lines: Vec<String> = self
                    .host
                    .groups()
                    .iter()
                    .map(|g| {
                        format!(
                            "- {}: {}",
                            g.name,
                            g.members
                                .iter()
                                .map(|t| format!("[{t}]"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
                    .collect();
                Ok(if lines.is_empty() {
                    "No groups".into()
                } else {
                    lines.join("\n")
                })
            }
            _ => Err("action must be list, assign or remove".into()),
        }
    }
}

/// `JSONSerialization` with `.sortedKeys` and no other options.
pub(crate) fn sorted_compact(value: &Value) -> String {
    copper_pagejs::render::compact_json(value)
}

/// Pretty, sorted, slashes unescaped (`[.prettyPrinted, .sortedKeys]`).
pub(crate) fn sorted_pretty(value: &Value) -> String {
    pretty_json(value)
}
