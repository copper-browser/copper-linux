# Changelog

Copper for Linux. Versions follow the `.deb` and the Flatpak; dates are
release dates.

## Unreleased

### Changed

- **Copper looks for updates every 15 minutes**, not every six hours.
- **Quitting asks first while something downloads.** Ctrl+Q or closing the
  window used to drop the download without a word, with nothing left to retry.

- The README says what Copper sends: the anonymous daily ping (Settings ›
  Privacy turns it off) and agent telemetry, which it left out.

### Fixed

- **A frozen window no longer empties your bookmarks everywhere.** When
  Copper's window didn't answer for 30 seconds during a Copper Cloud sync,
  the sync read it as no bookmarks (or spaces, settings, open tabs) and sent
  that to your other devices. It now sends nothing and tries again.
- **A lost session no longer deletes your spaces everywhere.** If Copper
  started without its saved session (or with an old one) while Copper Cloud
  synced spaces, it told your other devices that every space was deleted. Now
  a space only goes when you delete it; the missing ones come back from the
  cloud (Mac copper-browser/Copper#328).
- **Settings only the Mac has stay on Copper Cloud.** Changing a setting on
  Linux erased the ones Linux doesn't know (the see-through window, the
  right-click actions) for your Macs. They now stay, and so does anything a
  newer Copper adds to spaces, kept tabs and folders.
- **Pins outlive the space they were filed under on Copper Cloud.** If that
  space was no longer in the synced document, a merge dropped its pins on
  every device. They are now filed under the first space.
- **A deletion you confirmed is not asked about again.** Deleting a space
  or folder with many kept tabs asked a second time when another device had
  just synced, or when the cloud was out of reach for a minute; dismissing
  that question brought the space back.
- **An edit made just before another device's change arrives syncs at once.**
  A bookmark, setting or visit from that last second stayed on this computer
  until the next edit or reconnect.

## 0.8.2 — 2026-12-16

Bitwarden passkeys.

### Added

- **Bitwarden passkeys** (Settings › Passwords › Bitwarden, off by default;
  `bitwarden.passkeys`). WebKitGTK has no WebAuthn, so sites that offer a
  passkey fell back to a password. With the switch on, Copper is the page's
  authenticator for the passkeys in the unlocked Bitwarden vault: a sign-in
  uses the vault's passkeys for exactly that site (the site's own list, or
  the discoverable ones), after a sheet naming the site and the account
  (several passkeys: a chooser), and signs in Rust (ES256) with the key read
  from `bw` at that moment and overwritten right after. A non-zero counter is
  advanced and written back to the vault; 0 stays 0. A passkey a site
  creates is saved to Bitwarden in Bitwarden's own shape, after the same kind
  of sheet; with Bitwarden locked, creating is refused (there is no other
  passkey store here). A refused request is a bare `NotAllowedError` to the
  site. Agents don't use passkeys yet: a request from a tab that isn't in
  front is refused. Settings search finds it under passkeys, WebAuthn and
  FIDO2. [docs/passkeys.md](docs/passkeys.md). Copper for Windows shares it.

### Changed

- **Agent Telemetry** (copper-mcp, #67–#70): agent runs can report their
  kind, site area (allow-listed path segments only), last operation and
  failure kind; on by default when connected to Copper Cloud unless turned
  off in `intelligence.json`, and sent only to an explicitly configured
  collector URL.

## 0.8.1 — 2026-12-07

Sync fixes: every pin syncs, offline edits sync on reconnect, and a saved-account pick replaces the name box.

### Fixed

- **Every pin syncs, two on one site too.** With Copper Cloud syncing
  spaces, a site synced one pin, and pinning a second page of a site already
  pinned (a second Gmail, two Google Docs) closed that pin within seconds. A
  site's other pins now sync beside its first (the spaces document's
  `extra`), matched by the address each was pinned at (kept in the session,
  so browsing or a relaunch doesn't change it); only real copies (the same
  address) fold. Copper from before this version doesn't show them and
  can't remove them (Mac #285).
- **Edits made while Copper Cloud is out of reach sync when it is back.** A
  bookmark, a deleted bookmark or a setting changed while offline stayed on
  this computer until the next change here: a reconnect pulled what was new
  but sent nothing. A reconnect now pulls, then sends what changed here
  (history only once its backoff allows, so a stream that keeps reconnecting
  doesn't hammer a cloud refusing it) (Mac #275).
- **Picking a saved account replaces what the name box holds.** A few letters
  typed to narrow the list, or another account picked a moment before, used
  to stay in the box beside the picked account's password; now the picked
  name goes in (the short name an account goes by, `ada` for
  `ada@example.test`, is kept).

## 0.8.0 — 2026-12-02

Caught up with the Mac (through `21ae4fc1`): search engines, bangs and clean links; Recently Cleaned, drop-onto-tab folders, live & shared folders; Little Copper, Peek, Air Traffic Control, mini player, Float the Video; browser_read & coverage loop; real block lists, Firefox/Zen/Opera/Helium/Comet move-in, daily ping; layout/shortcuts/split view/profile isolation/Task Manager; and Chrome extensions + agent frames/isolated world.

### Added

- **Chrome extensions, shared half (for Copper for Windows).** A Chrome Web
  Store link or id is fetched from the store's update address, its CRX3 (or
  legacy CRX2) checked — the key must hash to the id asked for and sign the
  zip — unpacked into `Extensions/<id>`, and listed in
  `Extensions/installed.json` in the Mac's format; a folder with a
  manifest.json is copied in as `local-…`. Each unpacked copy carries a
  manifest `key` so it runs under the store's id. Manifest names, popups,
  options pages and the Mac's "It will be able to" words are read here.
  WebKitGTK has no WebExtensions, so Linux shows none (Mac `Crx.swift`,
  `Extensions.swift`, "Chrome extensions, on WebKit").
- **Agents work inside frames, where the engine reaches them.** On an engine
  that runs script in a page's frames (WebView2 on Windows), browser_snapshot
  shows each frame's content under its `- iframe` line, marked `[frame=f2]`,
  with refs like `f2:e7`; that ref, or `frame: "f2"` beside a selector, is
  clicked, typed into, hovered, selected, evaluated, read and screenshotted
  in its frame, real input landing at the frame's place on the page (scrolled
  in, a cover over it named). The Mac's words for a bad or gone frame. On
  Linux (WebKitGTK runs script in the main frame only) snapshots show the
  `- iframe` lines and a `frame` stays refused as before
  (copper-browser/Copper#181).
- **Copper's agent scripts can run in a world of their own.** The agent
  helper, Jev's helper and the trail are marked for Copper's own isolated
  world (`CopperAgent`), so a page can't see or replace `window.__copper`;
  only browser_evaluate and the console recorder run in the page's world, and
  browser_evaluate gets its element by a mark it takes off again. Used where
  the engine keeps such a world (WebView2); on Linux they stay in the page's
  world, as WebKitGTK forgets a named world between calls
  (copper-browser/Copper#181).
- **browser_read: many pages, or a web search, in one agent call.** 1–12
  addresses open at once in background tabs of their own, each read once it
  has really loaded (its own document, complete, titled, quiet a moment); the
  answer is each page's status, final address, title, and its text with its
  main part's links, or the values asked for (`want`). `search` runs 1–4
  queries on DuckDuckGo's no-script results and reads their top results; a
  blocked or empty results page runs again on Bing. Read tabs open no
  windows, cancel downloads and are not on the reopen list. The MCP
  instructions and the agent's own prompt now carry the research guide, and
  jev_run says it is for acting on a page, never for reading (it takes
  `seconds`); Jev's labels no longer name a select by its options
  (copper-browser/Copper#231).
- **The agent fills in missing rows.** When a question asks for rows of JSON
  and the answer leaves some without a value or a page it read, the agent in
  the window asks again for just those, ten rows to a helper, three helpers
  at once, and merges what they find. Settings › Agents › Fill in missing
  rows (`coverage` in `chat.json`, on by default) (copper-browser/Copper#231).
- **`copper shot --size WxH --scheme light|dark`** lays the page out at that
  viewport, or in that colour scheme, for one picture, then puts it back (on
  Windows; the Linux engine says it can't yet) (copper-browser/Copper#203).
- **Air Traffic Control's rules, shared.** copper-core `air_traffic` reads and
  writes `air-traffic.json` in the Mac's format (rules from an app or any,
  for any site, a host and its subdomains, a path under it or a `*`
  pattern, to a space and a tab, a new window or Little Copper; an
  Everything else; `adopt` for Arc's rules) and decides where a link from
  another app goes, with the Try a link line's words. copper-shell-core
  `peek` is Peek's page script (Shift-click a link, or — with `peek.pins` —
  a pinned tab's link to another site) and `Shell::loose_page` /
  `Shell::bring_in` let a page made outside the row (Little Copper's,
  Peek's) become a tab without loading again. Used by Copper for Windows;
  not wired into the Linux window yet (copper-browser/Copper#208).
- **What's New, the mini player and Float the Video, shared.**
  copper-shell-core `updatenews` shows a card once, on the first launch of a
  newer version (`whatsnew.seen`, the Mac's key); `miniplayer` is the
  sidebar mini player's model (which background tab plays, its Now Playing,
  play/pause and ±15 s; apps opt in with `miniplayer::start`); `float` is
  the Picture-in-Picture script (on its own, only a video you can hear).
  Used by Copper for Windows; not wired into the Linux window yet
  (copper-browser/Copper#223).
- **Recently Cleaned and Clean Up (Ctrl+Alt+K).** What the Today sweep, Clear
  and the new Clean Up Tabs (Ctrl+Alt+K, also in Ctrl+K) close is kept for a
  week, at most 100 a space, in `cleaned.json` (the Mac's file); private tabs
  never. Clear's Undo takes its entries back out. Copper for Windows lists
  them at the foot of Today; here only Clean Up has a key so far
  (copper-shell-core `cleaned`; copper-browser/Copper#210).
- **Drop a tab onto a tab to make a folder.** In a column that draws folders,
  the middle of a top-level Saved row folds the two into a new folder named
  by their site, or by the configured model for two sites; plus the shared
  folder operations Rename (children follow), Colour, Ungroup, Close Tabs in
  Group, New Group from Tab and Move to Folder (copper-shell-core `sidedrop`,
  `agents::groups`; copper-browser/Copper#210).
- **Live folders and shared folders, shared code.** A GitHub live folder (your
  open pull requests and review requests, refreshed every 5 minutes, unread
  dots, token in the credential store or `gh auth token`, `live-folders.json`)
  and shared folders (a Saved folder synced through any directory that
  syncs, the Mac's sealed `.cps` files, invite link and 24 words,
  `shared-folders.json`), with their timers. Copper for Windows draws them;
  Linux has no UI for them yet (copper-shell-core `live_folders`,
  `shared_folders`; copper-browser/Copper#226).
- **Search engines, sums, `.new` shortcuts and !bangs in the field.**
  Settings › General's engine list is the Mac's: Google, DuckDuckGo, Bing,
  Kagi, Perplexity, Ecosia and Brave Search (`search.engine`; Startpage
  goes, a stored `startpage` falls back to Google), plus a custom `%s`
  address in `search.custom`. Return on `doc.new` or `new doc` opens it (all
  seventeen `.new` shortcuts), and `!w paris` or `paris !w` searches the
  site from DuckDuckGo's 200 most used !bangs, any other !bang going to
  DuckDuckGo. The calculator, Tab-after-a-site and OpenSearch completions
  (`search.suggest`) are in copper-core `search` for the shells to wire
  (copper-browser/Copper#216, #221).
- **Copy Address copies a clean link.** `utm_*`, `fbclid`, `gclid` and their
  kin, and site-only trackers like YouTube's `si`, are dropped; every other
  parameter keeps its order and spelling. copper-core `clean_links` also
  makes Markdown links and `#:~:text=` highlight links, and copper-pagejs
  `tab::selection` reads the selected text (copper-browser/Copper#215).
- **Sidebar on the right, an interface size and a page frame** (shared
  settings `sidebar.right`, synced; `interface.size` small / standard /
  large at 0.875 / 1 / 1.15; `page.frame` none / thin / standard at 0, 3,
  7 points), and the column's width kept between 176 and 440
  (copper-browser/Copper#228).
- **Your own keys for every command** (`shortcuts`: command id → key, or
  none): the shared table checks a key needs Ctrl or Alt, isn't the
  system's or a fixed one, and asks before taking another command's;
  Reset puts one back, Reset All every one (copper-browser/Copper#224).
- **Split view holds three panes, side by side or stacked**, each its share
  of the room, kept on the tabs (`split` and `pane` in the session, as the
  Mac writes them) and restored in the same order, orientation and sizes;
  drop zones at the page's edges; Alt-click a link for a new pane; flip,
  stack, even out or separate the panes (copper-browser/Copper#214).
- **Each profile keeps its own history and passwords.** A place visited in
  a profile's tab is listed only in that profile's windows (Shared's are
  everyone's; `profiles` in `history.json`, as the Mac's); Copper Cloud is
  sent Shared's places only; a password saved in a profile's tab goes in
  its own drawer of the keyring (`Copper · <profile>`) and is filled only
  there and in Shared's (copper-browser/Copper#225).
- **Task Manager**: every loaded tab's process, memory and CPU since the
  last look, heaviest first, with Sleep (by the idle sweep's rules, saying
  why a tab stays awake) and End Process (copper-browser/Copper#227).
- **Real block lists.** The ad blocker now carries the Mac's lists:
  EasyList and uBlock filters (Ads), EasyPrivacy and uBlock privacy
  (Trackers), EasyList Cookie, uBlock and AdGuard cookie notices (Cookie
  banners) and a regional list for each language you read, each compiled
  once per version and then only looked up. Settings › Privacy › Blocking
  switches each kind (`shield.ads`, `shield.trackers`, `shield.cookies`,
  `shield.regional`) and takes your own filters: `||host^`, a host or
  hosts-file line, `##selector`, `site.com##selector`, or a filter list's
  address fetched again once a day (`shield.custom.rules`,
  `shield.custom.url`). Element hiding is held to documents. As on the Mac
  (copper-browser/Copper#211, #238).
- **Move in from Firefox, Zen, Opera, Helium and Comet.** Firefox and Zen
  bring bookmarks and history (`places.sqlite`) and open tabs from the
  session file (Firefox windows, pins and tab groups; Zen spaces, Essentials
  and pinned tabs); Opera, Helium and Comet move in like the other Chromium
  browsers. Arc's Air Traffic Control rules and archived tabs are read
  (copper-import `arc`) but stay in Arc for now: there is no Air Traffic
  Control here yet (copper-browser/Copper#212, #218).
- **An anonymous daily ping.** At most once a UTC day,
  `copper.exowatt.com/ping` hears the version, the system and the
  processor, with first-of-the-week/month flags; nothing else is kept but
  the day of the last ping (`ping.last`). Settings › Privacy › Usage turns
  it off (`ping`); never from a test world or a debug build
  (copper-browser/Copper#222).

### Fixed

- **History search finds words in any order**, and then letters in order
  ("ghpr"), as the command bar does (copper-browser/Copper#204).
- **Big pins doze only when memory is short.** A pinned page over 300 MB left
  two hours sleeps only within ten minutes of the system saying memory is
  short, never on the clock alone, and one left long loads at launch (one
  asleep at quit stays asleep) (copper-browser/Copper#238).
- **Copper Cloud folds unfiled copies of a Saved tab.** An unfiled Saved tab
  at the same address as one kept in that space goes on apply, merge and
  send, and folding them is no loss for the brake (copper-browser/Copper#237).
- **Update checks compare every part of a version**, so four-part versions
  like `1.0.20261125.130` order correctly (copper-browser/Copper#223).

## 0.7.0 — 2026-11-24

Caught up with the Mac: Tidy, a morning page, pin lights, heavy pages and big pins sleep, a dozen new agent tools, safer agent sign-ins and a faster, surer Jev.

### Added

- **Tidy files your loose tabs into folders.** With three or more loose tabs
  in a space, "Tidy" stands on the line above them (also Ctrl+K › Tidy
  Tabs): one click files them into a few named folders in Saved, reusing a
  folder the space already has when it fits, and Undo (or Ctrl+Z) on the
  pill that follows puts every tab back where it was. With a model set up in
  Settings › Intelligence, the model names the folders from the tabs' titles
  and sites only, never their pages; without one, or if it takes over 8
  seconds, tabs are filed by site, two or more to a folder. A tab that fits
  nowhere stays loose, and private tabs are never filed. As on the Mac
  (copper-browser/Copper#200).
- **A morning page, once a day.** Settings › General › Morning page takes an
  address; the first launch, return to Copper or wake after 3 AM opens it as
  the active tab (or brings back the tab already showing it), and every other
  launch that day restores as it always did. Empty, the default, is off. The
  hour is `daily.hour` in `settings.json` (`"daily.hour": 4`); `daily.shown`
  keeps it to once a day (copper-shell-core `daily`). Waking is logind's
  `PrepareForSleep`, so the Flatpak may now talk to `org.freedesktop.login1`
  on the system bus. As on the Mac (copper-browser/Copper#198).
- **A light on pins with something new.** A pinned tab whose page title
  starts with an unread count, like `(1) Paper`, `(3) Inbox` or Gmail's
  `Inbox (3)`, wears a small copper dot on its square in the column and the
  tab row until you go to it. A sleeping pin keeps its dot (copper-shell-core
  `pinlight`). As on the Mac (copper-browser/Copper#199).
- **Heavy pages you've left give their memory back.** A page holding more
  than a thirty-second of this computer's memory (at least 500 MB: X,
  Gmail, YouTube) sleeps once you've left it half an hour, however few tabs
  are open, a space's own tab included; a tab an agent opened for itself
  sleeps the same way once the agent is done with it. The pages that may
  sleep keep at most a sixteenth of memory between them; past it the ones
  left longest go first. Pins, sound, calls, downloads, anything typed and
  a page an agent is using stay awake. Copper weighs each page by its web
  process (its proportional set size, so a process two tabs share is
  counted once), and `browser_perf_probe` lists what each page held at the
  last sweep. As on the Mac (copper-browser/Copper#131, #181).
- **Pinned tabs never unload.** Every pin has its page from launch, loaded
  in the background after the window is up, until you unpin it. Ctrl+W on a
  pin steps away to the tab you used last and leaves the pin loaded; a
  pin's page that closes out of sight is loaded again on its own (three
  times in ten minutes at most). As on the Mac (copper-browser/Copper#134).
- **Let big pins sleep** (Settings › Tabs, on unless you turn it off;
  `copper pins sleep on|off`): a pin over 300 MB you haven't looked at for
  two hours sleeps, and stays asleep after a relaunch until you go to it.
  `copper pins` lists every pin's state. As on the Mac
- **Agents read and keep the browser's own state.** `browser_history`
  searches your history on this computer, newest first (for agents you run
  here, not linked apps). `browser_bookmarks` lists your bookmarks with the
  folders they are in, searches them, or adds a page. `browser_spaces` lists
  your spaces and moves an agent's own off-screen tab into another one,
  never a pinned tab or the one on your screen. `browser_downloads` (and
  `copper downloads [--wait SECONDS]`) lists what the agent's tab, or a
  popup it opened, downloaded and where each file went. As on the Mac
  (copper-browser/Copper#181).
- **Agents click a point, and hand a step back to you.**
  `browser_mouse_click_xy` clicks a spot on a canvas or a map, in the CSS
  pixels of a screenshot, and says what is there. `browser_handoff` shows a
  bar at the bottom of the window that holds the agent's tab, "<agent>
  needs you on <tab>: <message>", with Show, Done and Not now, and the
  agent waits for your answer; nothing moves until you click Show. As on the
  Mac (copper-browser/Copper#181).
- **Agents save logins and backup codes to Bitwarden.**
  `browser_vault_save` and `browser_vault_note`, and `copper bitwarden
  save -` / `note -` (the values come on stdin, never as arguments), keep a
  login an agent was given (with its two-step seed) or a secure note in the
  vault Copper has open. A new item goes to the Agents folder unless every
  item is shared with agents, so `copper signin` can use it at once; a saved
  item changes only when it is shared with agents. The answer is the item's
  id, name and folder, never a value, and an error has every value cut out.
  As on the Mac (copper-browser/Copper#136).
- **Jev finishes what it starts, faster.** A field's text goes in as one
  real edit, so a site's suggestions open; places, names, airport codes and
  dates the goal says outright (*from Zurich to London on January 20, 2027*,
  in seven languages) are typed without asking a model, and when one is
  needed a fast small one is asked first and its answer is kept for the run;
  after typing into a lone search box Jev presses Return; the page is read as
  soon as it stands still, a new page as soon as it is parsed; and a checkbox
  drawn by its label can be clicked. `jev_run` takes `private: true` for a
  tab that keeps nothing. As on the Mac (copper-browser/Copper#181).
- **Jev waits for a page's answer, and never sends a payment twice.** Jev
  now hears what a page asks its server, from the same log as
  `browser_network_requests`: a WAIT or a click waits for those calls to
  come back before Jev decides
  again, and a click the page has not answered gets a second first. A form
  or a POST the page took without a word is never sent again — Jev is asked
  whether the goal is met and the run ends "submitted, no confirmation
  shown" — while a search, a retry or a Reload may go again; the same button
  clicked twice on an unchanged page becomes a WAIT, then the run stops.
  Each step's trace says what it sent and which calls it made. As on the
  Mac (copper-browser/Copper#181).
- **Jev says Done only when sure.** A DONE or BLOCKED under 80% gets a
  second look once the page has settled in full; still doubtful, the run
  ends "unsure" ("Not sure it worked" in the chat), as does a DONE whose
  value typed from the goal the page doesn't show. A page asking "I am
  human" ends the run and is handed back, sponsored links are left out, and
  the LLM decider's retry says what was wrong. As on the Mac
  (copper-browser/Copper#181).
- **Jev reaches further and sees more of the page.** A link the goal names
  above or below the screen is offered and scrolled to on the click, four
  scrolls that find nothing new end the scrolling, a date picker shows only
  the goal's months, and Jev's read covers open shadow roots and same-origin
  frames, so it can click and type in them. The settle no longer counts a
  page writing the same value again or restyling an element every frame. As
  on the Mac (copper-browser/Copper#181).
- **Jev answers questions and gets past search panels.** A goal that asks
  something ("what is…", "tell me…") ends DONE when the answer Jev read is
  found on the page, and `jev_run json: true` returns that `answer` with the
  page's words around it (`snippet`). A control with something drawn over it
  (arXiv's search panel) is left out and Jev uses what is on top instead of
  calling the page one that "kept changing"; once the panel is closed the
  control is offered again (the Mac keeps it out after a click). As on the
  Mac (copper-browser/Copper#182).
- **An agent's click waits for a page that leaves a moment later.** A
  click whose page navigates from a short timer or once a data request
  comes back now answers on the new page (a second at most), not the old
  one. As on the Mac (copper-browser/Copper#181).
- **Agents answer a page's questions and file choosers, save PDFs, and
  read its requests, cookies and permissions.** An alert, confirm or prompt
  on an agent's tab no longer waits unseen or pops up over your window: it
  is listed under `### Dialogs` in the agent's next answer and
  `browser_handle_dialog` answers it (or arms the answer before the click);
  moving on closes it as a closed dialog would. `browser_file_upload`
  answers the file chooser a click opened, arms the next one, cancels, or
  drops files on a drop zone (`ref`); paths are checked first.
  `browser_pdf_save` prints the page to a paged PDF (the downloads folder
  unless told where). `browser_network_requests` lists what the page
  fetched since it loaded, with method, status and kind, heard from WebKit,
  not from the page. `browser_cookies` lists, sets and deletes the tab's
  site's cookies; HttpOnly values need the site shared with agents in
  Settings › Passwords › Agent access. `browser_permissions` grants or
  revokes geolocation, camera and microphone per site, and a granted page
  gets the position the agent gives. New CLI verbs: `copper hover`,
  `select`, `scroll`, `wait`, `back`, `forward`, `upload`, `dialog`, `pdf`.
  (`copper-mcp` `dialogs.rs`, `page_tools.rs`; `PageView`'s agents' page
  tools; WebKitGTK `agent.rs`; `docs/fixtures/agent-page-tools-e2e.py`.)
  As on the Mac (copper-browser/Copper#181).

### Changed

- **The tool list an agent reads at the start of every session is a third
  smaller** (about 24 KB with eight more tools, was 36 KB; 19 KB before you
  have a canvas): one-line descriptions as on the Mac, `reason` and `tab`
  explained once, the canvas tools other than `canvas_create` and
  `canvas_join` listed only once you have a canvas, and `canvas_apply`'s op
  shapes handed over with the first `canvas_read`. As on the Mac
  (copper-browser/Copper#181).
- **Tabs and pins always show the site's own icon.** The "Tabs show: Site
  icons / Letters" choice is gone from Settings › Tabs; a site whose icon
  hasn't arrived yet shows a plain globe, never a letter, in tabs, pins,
  Ctrl+K and History. An old `letters` setting is simply not read, and the
  choice no longer syncs. As on the Mac (copper-browser/Copper#181).
- **A page that can't load says so plainly.** "Can't connect to <site>",
  why in one line (no site at that address, the site refused the
  connection, took too long, the connection isn't secure, no connection),
  a Try Again button with its key (Ctrl+R) and the engine's own words under
  Details. As on the Mac (copper-browser/Copper#181).
- **http pages say "Not secure" under the pointer.** Rest the pointer on
  the address of a page over plain http and it says so. As on the Mac
  (copper-browser/Copper#181).

### Fixed

- **A page that keeps closing as it loads stops.** The page on screen whose
  process goes away is loaded again at once; the third time in half a
  minute Copper stops and says “This page keeps closing as it loads.” with
  Try Again, instead of reloading for ever. As on the Mac
  (copper-browser/Copper#127).
- **A tab id made only of digits names that tab.** About one short tab id in
  fifty is all digits; eight digits or more, or a leading zero, is always an
  id, and a short number past the end of the row that begins exactly one
  tab's id is that tab. Small numbers and JSON numbers are still places in
  the row. As on the Mac (copper-browser/Copper#125).
- **An agent fills a login only on the exact address it was saved for.**
  Scheme, host and port must match: `www.example.com` and `example.com` are
  two sites unless the saved item lists both, a login saved from an `http://`
  page or another port is filled only there, and a login kept as a bare
  `localhost` or `127.0.0.1` is never filled by an agent (any server on the
  computer answers there; you can still pick it from the list yourself). The
  same holds for a custom field an agent fills. Copper now keeps the scheme
  and port of the passwords it saves, and of the rows a CSV or Chrome import
  brings. As on the Mac (copper-browser/Copper#181).
- **Agents' fills stay on the page and address they were meant for.** A
  sign-in, one-time code, card, identity or custom field an agent fills goes
  to the page the call started on, and only while that page is still of the
  same origin: a page that navigates during the call gets nothing. A row
  picked from the list under a sign-in box is held to the same rule. As on
  the Mac (copper-browser/Copper#181).
- **An agent whose tab was closed is never moved onto yours.** Until it opens
  another, it can only read the tab on screen; anything that would change a
  page is refused with "your tab was closed". `browser_close` closes only the
  agent's own tab, a tab named with `tab` that closes during a call fails the
  call, and an agent without a tab can't have Jev read yours into a model.
  As on the Mac (copper-browser/Copper#181).
- **A one-time code an agent fills is sent.** `browser_sign_in` with
  `what: otp` sends the code's own form; a code page has no password box to
  send from, so `submitted` was always false. As on the Mac
  (copper-browser/Copper#181).
- **A card or identity in the Agents folder counts as shared with agents**,
  as a login there does (a `copper-agent: deny` field still keeps it back).
  Naming an account that is not shared says where to share it. As on the Mac
  (copper-browser/Copper#181).
- **Pages can't pass their words off as Copper's.** A page's title comes back
  to an agent as one quoted line, and the text of a snapshot, a page read,
  a find or the console comes back fenced as untrusted page content, with a
  fence the page can't forge. As on the Mac (copper-browser/Copper#181).
- **Agents' page tools say what really happened.** `browser_evaluate` takes
  a plain expression as well as a function and awaits a Promise (so does
  `copper eval document.title`), and a page error shows its own message. A
  click on something under a cookie wall, hidden or off the page is an
  error naming what's in the way, not "Clicked". Typing into a read-only or
  disabled field, an unmatched option, a form field that wasn't filled, an
  unknown key, back or forward with no history, a `browser_wait_for` that
  runs out or is negative, and a bad `browser_groups` call are errors that
  name the next step. Absurd numbers (`deltaY: 1e100`) are refused, and
  scrolling a row scrolls the list around it (`docs/fixtures/page-tools-e2e.py`).
  As on the Mac (copper-browser/Copper#181).

## 0.6.4 — 2026-11-17

Agents never see a secret Copper filled.

### Fixed

- **A secret Copper filled never reads back out to an agent.** A password,
  one-time code, card number or code, or vault field Copper put into a page
  reads as `•••• (secret, hidden)` in everything an agent or a model is
  handed: `browser_snapshot`, `browser_get_text`, `browser_find`,
  `browser_evaluate`, console and network listings, Jev's and
  `jev_extract`'s reads, screenshots (the boxes are masked for the picture
  and put back after), errors, the agent pane and the driver timeline.
  Password, code and card boxes read as the placeholder even when Copper
  didn't fill them, and every secret Copper filled is also taken out of any
  text the page copies it into, for as long as the tab lives and only in
  memory (`copper-mcp` `secrets.rs`). `browser_sign_in` puts a password only
  into a real, shown password box beside the account it belongs to: it
  refuses a text box, a box holding another account, and a page that copies
  the password elsewhere (every copy is emptied). As on the Mac
  (copper-browser/Copper#188).

## 0.6.3 — 2026-11-17

Agents picture any part of a tab, in HD.

### Added

- **Screenshots of any part of a tab, in HD.** `browser_take_screenshot`
  takes `selector`, `region`, `padding` and `scale` (1–4) as on the Mac: an
  element comes out whole even when it is taller than the window, a region
  is in CSS pixels (the page's with `fullPage`), and scale 2 or more is the
  page drawn again, not enlarged, for an agent's background tab. `filename`
  may be a folder (`copper-YYYYMMDD-HHMMSS.png`) and its folders are made;
  the answer starts with what was pictured (`Screenshot 520×280 PNG at scale
  2 of #box-b.`). `copper shot` takes `--ref`, `--selector`, `--region
  X,Y,W,H`, `--padding`, `--scale` and `--hd`, and doesn't write again a
  picture Copper saved. The answer's own image stays small for the model:
  scale 1 when an HD picture went to a file, never over 8000 px a side, and
  it says so (`The image here is 240×120 at scale 1; the file has the full
  picture.`). A full page is from the page's top whatever its scroll, at
  1 px per CSS px × scale, up to 20000 px tall. (`copper-mcp`
  `screenshot.rs`, `PageView::capture`, WebKitGTK `capture.rs`.)

## 0.6.2 — 2026-11-10

Sign in with Claude in the shared crates, and picking a saved account on Google's sign-in page fills it in.

### Added

- **Sign in with Claude, in the shared crates.** The Mac's Claude account
  (`ClaudeAccount.swift`, `Claude.swift`) with no toolkit: claude.ai's
  OAuth with PKCE through a loopback listener, the paste-the-code fallback,
  a refresh five minutes before the token runs out (one at a time; a
  refresh turned away signs out) and the tokens in `claude.json` (0600).
  Signed in, the model lane is the account's: the agent pane, Jev's typing
  and Check ask Anthropic's Messages API the way Claude Code does, and
  `copper claude status|signin|paste|signout|cancel` works. Windows draws
  it in Settings › Intelligence; on Linux `copper claude signin` signs in
  for now. (`copper-mcp` `claude`, `copper-shell-core` `claude`,
  `chat/wire.rs`.)

### Fixed

- **Picking an account on Google's sign-in page fills it in.** A sign-in
  that asks for the name first (Google, Microsoft) has no password box on
  its first page, so picking a saved account said "Couldn't find the
  sign-in fields anymore". The name now goes in alone and the list comes
  back on the password page. The Mac has the same gap. (`forms/relay.js`
  `fillName`, `forms/watch.rs`.)

## 0.6.1 — 2026-10-30

The Mac's keys and small touches: fold the column, stop sound, print, full screen, space keys, Recently Closed, the Clear seam, camera choices remembered.

### Added

- **The Mac's and Windows' missing keys.** `Ctrl+S` hides or shows the
  column (for this session; the field stays over the page), `Ctrl+Shift+M`
  stops the sound in the tab, `Ctrl+Shift+U` opens Hidden on This Site,
  `Ctrl+P` prints, `F11` is full screen, `Alt+1`–`Alt+9` jump to a space and
  `Alt+N` makes one, and `Ctrl+Shift+O` opens your Personal canvas, as on
  Windows. Each shows its key in Ctrl+K, and "Switch to …" rows show their
  space's `Alt` digit. (`actions.rs`, `canvas/mod.rs`, `features/curtain.rs`.)
- **Recently Closed in the empty Ctrl+T.** The two tabs closed last, newest
  first; Return brings the first back where it was
  (`copper_shell_core::palette::complete`, `Browser::reopen_closed_at`).
- **"↓ Clear" on the seam (Copper#96).** Hovering the hairline between
  Saved and Today shows a small round button at its end that clears the
  space's loose tabs; at rest it is the plain hairline, same height.
- **Camera and microphone answers are remembered per site**, as on the Mac:
  a site you allowed or refused is not asked again (never in a private
  tab). Settings › Privacy › Permissions › Camera and microphone has
  **Forget choices** (`copper_shell_core::permit`, the same `capture.` keys
  as Copper for Windows).

### Changed

- **`Alt+1`–`Alt+9` pick a space, not a tab** (`Ctrl+1`–`Ctrl+9` still pick
  tabs), and **`Ctrl+Shift+O` is the Personal canvas**: Bookmarks is in
  Ctrl+K, as on the Mac and Windows.
- **Toasts stay as long as they take to read**: 2–6 s by their length (the
  Mac's 1.7–6 s rule, `copper_shell_core::view::toast_time`, in whole
  seconds), instead of always 2 s.

## 0.6.0 — 2026-10-30

Catching up with the Mac: folders in the column, Ctrl+Tab in most-recent order, Archive Today, Settings › Intelligence, two-step codes that fill themselves, Jev's Fast mode, and Clear History that reaches Copper Cloud.

### Added

- **Ctrl+Tab in most-recent order works.** With Settings › Tabs ›
  Ctrl+Tab switches to › "The tab you were on before", Ctrl+Tab goes to
  the tab you used last; keep Ctrl held and each Tab goes one further back,
  and the order only changes when you let go, as on the Mac. Ctrl+Page
  Up/Down still walk the row. (shell-core `recent.rs`, `Shell::switch_tab`,
  `tab_cycle_ended`; `window/mod.rs`, `actions.rs`.)
- **Archive Today after 12h / 24h / 48h / Never** (Settings › Tabs › Tabs
  you leave). Today rows nobody has looked at for that long close
  themselves and wait in Reopen Closed Tab — never the tab on screen, a
  pin, a Saved row or a canvas. Swept at launch, every half hour, and when
  you switch to a space. Same setting as the Mac's, synced by Copper Cloud.
  (shell-core `archive.rs`, `Shell::archive_today`.)
- **Zoom is remembered per site.** Ctrl+= on a site, and its pages open at
  that size from then on; Ctrl+0 forgets it. Kept as the Mac keeps it
  (`zoom.<host>`), never from a private tab. (`Shell::zoom`, `pages.rs`.)
- **Settings › Cloud › Delete history on cloud.** Pick a time range and,
  if you like, one site; Copper asks before deleting it from Copper Cloud
  for every device, as the Mac does. History here stays. The card's words
  and choices are shared (`copper_shell_core::cloud::eraser`), so Copper
  for Windows can draw the same card from them. (`cloud/page.rs`;
  docs/cloud.md.)
- **Settings reopens at the page you were last on** (`settings.page`, the
  Mac's page names; a page Linux doesn't have opens General).
- **Search in Settings.** The search button finds rows by their titles.
- **The command palette offers "Install <addon> <version> for the Agent
  sidebar"** while an addon update waits, as the Mac's does.
- **Folders in the column, as the Mac draws them (GroupsUI).** Saved and
  Today show their folders — yours and the ones synced from the Mac through
  Copper Cloud — as a line with the folder in its colour and its name, its
  tabs stepped in under it, folders inside folders stepped in again. Click a
  folder's line (or press Return) to shut or open it; that stays as you left
  it on this computer. Drag a row into a folder, out of one, across the seam
  or onto the favourites: the line shows where it will land, stepped in when
  it lands in a folder. **Remove from Folder** is on a filed row's menu.
  Renaming or ungrouping a folder is not here yet. (`window/column.rs`,
  `window/tabs.rs`; the flat `window/dropzone.rs` gives way to
  `copper_shell_core::sidedrop`.)
- **Settings › Intelligence (Copper#115, #118).** Between Extensions and
  Agents, as on the Mac: the gateway's API key and address, the model size
  (Haiku, Sonnet, Opus) with the name it asks for, Model names under
  Advanced, **Check** (one small question to Jev and one to the gateway,
  answered in plain words), and the Jev key with **Get a key**
  (console.typesafe.ai). Keys Copper Cloud provides say so and their boxes
  fade. No Claude account sign-in yet, so there is no Use chooser: the API
  key is the lane. Agents › Jev mode's key row now points here with **Add
  key**, and its Advanced holds the **Text model**. Everything is still
  kept in `intelligence.json`. The Check's words live in copper-mcp
  (`intelligence::check`), for Windows to share. (`features/settings/
  intelligence.rs`, `agents/settings.rs`; docs/agents.md.)
- **Jev runs in Fast mode, as on the Mac.** Unless `jevFast` is `false` in
  `intelligence.json`, Jev types the values your goal quotes without asking a
  model, fills a whole form in one go, and the pointer glides only when you
  can see the tab — about twice the actions a minute. `jev_run` and
  `jev_step` take `strategy` (fast, literal, burst, lean, paste, watch, turbo,
  classic, llm) and `model`; `jev_run` takes `json` for a timing trace; and
  `copper run` has `--strategy`, `--model` and `--json-run`. What Jev sees
  (pictures) is not here yet.
- **Two-step codes fill themselves.** Right after you sign in by picking an
  account that has a code (Bitwarden or 1Password) from the list, the code
  page fills itself: once per pick, within ten minutes, only on that
  account's site and only into a box that is clearly a code box. Copper
  never presses the button. Settings › Passwords › **Fill two-step codes**
  turns it off, as on the Mac. (`forms/watch.rs`, `forms/relay.js`.)
- **Settings › Passwords has the Mac's other switches.** **Fill addresses
  and cards** turns the identity and card lists off, and Bitwarden has
  **Auto-lock** (5, 15 or 60 minutes, or Never). Bitwarden and 1Password
  now stay unlocked between launches until you turn it off, as on the Mac.
- **Passwords in and out as CSV.** Settings › Passwords › Import and export
  takes a passwords CSV from Chrome, Firefox, Safari or a password manager
  (**Choose File…**) into the keyring and says what happened, and
  **Export…** writes every keyring password to a CSV readable by you only,
  after a confirmation. (`forms/csv.rs`.)
- **Add and copy saved passwords.** Saved passwords has **Add a password**
  (site, username, password) and a copy button on each row.
- **Jev can sign in and fill cards and addresses.** On a page with a
  password field and an account shared with agents, Jev's controls include
  SIGN_IN; with card or address fields and a shared card or identity,
  AUTOFILL_CARD and AUTOFILL_IDENTITY — as on the Mac. The secret never
  reaches the model. (`forms::mcp::jev_extras`.)
- **`copper intelligence status|sources|refresh|set|reload`.** The model
  keys in the running Copper from the command line, as JSON and never a key;
  `set` writes `intelligence.json`, and `-` reads a value from stdin. On
  Windows too. (docs/agents.md.)
- **Let it back in.** After Stop, the capsule over the page offers **Let it
  back in** for the 30 seconds an agent's calls are refused; pressing it
  accepts them again now, as the Mac's driver card does.
- **`canvas_list` names your invitations.** Canvases you've been invited to
  and haven't answered come back as `invitations` (`{canvas, from}`).
- **Open the Chrome guide.** When tabs or bookmarks come over from Chrome,
  the Bring In summary offers the "Switching from Chrome" canvas, as the
  Mac's move does.

### Changed

- **Addons: an unknown bridge method, or `voice.*` here, answers
  `bad_request`** (`No bridge method "…"`), the Mac's code and words, not
  `unavailable`. Addons still leave their mic out. (docs/addons.md.)

### Fixed

- **Clearing history, or removing a page from History, now reaches Copper
  Cloud.** Docs said it did; only the Mac and Windows did. While history
  syncs, Clear History deletes it on the cloud too and its question says
  so, and a page removed in the History panel goes from the cloud as well.

## 0.5.2 — 2026-10-30

Settings has the Mac's pages, in the Mac's order, and is shorter.

### Changed

- **Settings has the Mac's pages, in the Mac's order (Copper#115–#118).**
  The rail reads General, Tabs, Extensions, Agents, Passwords, Privacy,
  Cloud, About (Spaces and Intelligence take their places if Linux ever has
  them). Appearance is no longer a page: its Light/Dark/System row is on
  General › Copper on this computer, and Left/Top is the first row of a new
  **Layout** group on Tabs, with Tabs show. Addons' page is called
  **Extensions**, and Updates is **About**, whose group is now called
  Updates. Agents is shorter: "The key" is gone — the port and bearer token
  fold under **Advanced** at the foot of the MCP server group, whose
  description is the "Agents act as you" note (and this session's tool
  calls); the two Copy config rows are one **Copy for another agent** row
  with **Copy config** and **Copy stdio config** side by side; and the Jev
  key row shows only while Jev mode is on and the key is missing. Passwords
  › Agent access lists accounts only while sharing everything is off.
  Ctrl+Tab and the agent rows take the Mac's shorter subtitles.
  (`window/settings.rs`, `features/settings/`, `features/updates.rs`,
  `agents/settings.rs`, `forms/settings.rs`; docs/agents.md, docs/addons.md.)
- **Addons' bridge has `copper.voice` (Copper#119).** There is no native
  voice on Linux, so `voice.*` answers "unknown method" and addons hide
  their mic.

## 0.5.1 — 2026-10-29

Copper Cloud: a computer can only overwrite what was changed on it, and a
sync that would unfile or remove many kept tabs asks first.

### Fixed

- **A computer can only overwrite what was changed on it (Copper Cloud
  spaces; incident 2026-10-28, cu-2th).** One device whose state merely
  lacked a filing — a copied session, folders made elsewhere — could win
  the merge against an unchanged server and unfile every tab in a folder on
  every device. Now each change made here to filing and kept tabs is
  recorded as an intent (`copper_cloud::sync::intent`, kept in
  `cloud-sync.json`), and where the base has an entry only an intent lets
  this device's copy through. The first spaces sync after launch or a
  reconnect pulls and applies the server's copy first. A publish or apply
  that would unfile or remove more than 10 kept tabs (or drop a folder that
  holds tabs, going out) is held and asked about — *Sync It* / *Undo Here*,
  or *Accept* / *Keep Mine* — through the shell's own question, so Copper
  for Windows asks too. Every spaces publish and apply is logged
  (`copper_cloud::sync`, now on by default). Same semantics as the Mac.

## 0.5.0 — 2026-10-28

Calendar peek on the Calendar pin, folder-aware dragging, and pins that
sync once per site.

### Added

- **Calendar peek.** Rest the pointer on a Google Calendar pin for half a
  second and a card beside it lists your meetings in the next 12 hours (up
  to four, soonest first), with **Join** for a Meet, Zoom, Teams or Webex
  call; all-day, cancelled and declined events are left out. It reads the
  calendars whose secret iCal addresses you add in Settings › Tabs ›
  Calendar, kept in `calendar.json` (0600) on this computer and never sent
  through Copper Cloud. The reading is the toolkit-free `copper-calendar`
  crate, for the Windows shell to draw too.

### Fixed

- **Dragging a tab in the column, as the Mac does (Copper#113).** Over
  its own place no marker shows, since letting go there moves nothing. With
  no favourites yet, a dragged row opens a *Drop here to pin* square where
  they go, so a row can still be pinned by dragging. The folder-aware drop
  placement Copper for Windows draws (`copper_shell_core::sidedrop`) and
  **Remove from Folder** (`agents::groups::take_out`) live in the shared
  crate; this window does not draw folders yet.
- **Pins sync once per site (Mac: Copper#92, #109–#111).** Pins are keyed
  once, under the first space; a pin for a site already pinned here takes
  that pin's key instead of pinning it again; every spaces merge keeps one
  pin per site (the lowest key); a second pin for a pinned site closes; and
  a pin another device re-keys keeps its page rather than closing and
  reopening.
- **Start-up reads history.json beside the session**, and visits synced
  from other devices write history once a minute instead of on every pull.

## 0.4.1 — 2026-10-19

Company sign-in in Settings › Cloud, and `copper://cloud/join` links that
open it.

### Added

- **Continue with Google in Settings › Cloud.** Paste a sign-in link
  (`copper-cloud://HOST/#sso=google`) where a link code goes: the page shows
  the host and the fingerprint, and a *Continue with …* button named the way
  the instance names its provider. The browser opens; the row becomes a
  spinner, *Finish signing in in your browser…* and **Cancel**. Signed in,
  it is kept exactly like a pairing and sync turns on with the default
  switches through the window's own sync. A self-signed instance with no
  `fp=` gets the same compare-and-trust step as a pairing code. Refusals
  are in words: *Use your @exowatt.com account*, *Nothing came back from the
  browser in 5 minutes — try again*.
- An instance connected with a link code that offers single sign-on shows
  **Continue with Google** above the email and password form; when its admin
  turned password sign-in off (`password_signin: false`), the form waits
  behind **Sign in with a password instead**.
- **`copper://cloud/join?code=…` opens Settings › Cloud** with the code
  filled in — from the command line, from a second `copper` handing it to
  the running one, from `GApplication.Open`, or typed into the address field
  (which offers *Join Copper Cloud — HOST*, never a search). A sign-in link
  starts the sign-in at once. A link for another instance than the one
  Copper is connected to never switches it: the page says *This link is for
  HOST* with Dismiss (and Disconnect and use it…, which asks first); one for
  the instance it is signed in to says *Already signed in to HOST as EMAIL*.
- The palette has **Join Copper Cloud — Link Code, Join Link or SSO
  Sign-In…** while not signed in (Settings has no search on Linux).
- The sign-in and the join-link decisions live in copper-shell-core
  (`cloud::sso`, `cloud::join`), toolkit-free, for the Windows shell to draw
  too.

### Fixed

- Settings › Cloud said *Plain HTTP on this device* for an instance with a
  publicly trusted certificate and no pin; it says *Publicly trusted
  certificate* now.

## 0.4.0 — 2026-10-19

Addons: the Agent sidebar, filled by your Copper Cloud.

### Added

- **Agent sidebar (Ctrl+E).** A pane on the right of the window, full height,
  340–620 px wide (`agent.paneWidth`, as on the Mac). It keeps running when
  hidden. With no addon it says so and points to Settings › Addons.
- **Addons from Copper Cloud.** Copper asks the linked cloud which addon fills
  each slot (`/v1/addons`) at launch, on link or account changes, every six
  hours, on Settings › Updates › Check now and on the cloud's event stream. A
  new addon or version is downloaded, checked against its SHA-256 and staged;
  Settings › Updates and a toast say "Update available — NAME VERSION for the
  Agent sidebar", and **Install** loads it without a relaunch.
- **Settings › Addons** lists installed addons, turns one off on this computer,
  removes one, and checks for updates. It replaces the page that said
  extensions aren't available.
- **`copper-addon://`**: addons run from their verified bundle in a view of
  their own, with a strict content policy, their own storage, no off-origin
  navigation, and the bridge v1 API (`copper.info`, `copper.identity`,
  `copper.settings`, `copper.storage`, `copper.fetch` for the hosts their
  manifest names, `copper.openUrl`, `copper.page.current`,
  `copper.oauth.authorize` in a sign-in window, `copper.ui.close`).
- `COPPER_ADDONS_DEV_DIR` runs an addon folder directly in a test world, and
  `COPPER_SELFTEST=addons` checks the whole path. See
  [docs/addons.md](docs/addons.md).

## 0.3.0 — 2026-10-19

Copper Cloud single sign-on, and Copper as an agent's own browser with no
display.

### Added

- **`copper cloud pair CODE`** pairs this profile with Copper Cloud while
  Copper is not running: it links, signs in, adopts the device id the server
  answers with, and writes `cloud.json` and the sync switches, so the browser
  syncs as soon as it starts. `--sync none|all|tabs,bookmarks,…`,
  `--name NAME`, `--trust FP` and `--json`
  (`{"ok":true,"email","device_id",…}`). It refuses while a Copper window owns
  the profile, and never prints the session token or a key.
- **`copper cloud sso [CODE]`** signs in with your company account in the
  system browser: a loopback redirect on `127.0.0.1` with PKCE (S256) and a
  state check, a 5-minute wait, and plain-words errors (`sso_domain` → "Use
  your @example.com account"). Sync turns on as with pairing.
- **`copper cloud status`** shows the link, the account, this device, the
  sync switches, and where the model keys come from, without a key.
- Copper Cloud **sign-in links** (`copper-cloud://HOST/#sso=google`, `fp=`
  optional) and **deep links** (`copper://cloud/join?code=…`) are recognised
  wherever a code is read. The desktop entry registers
  `x-scheme-handler/copper`.
- **`COPPER_ROUTER_URL`, `COPPER_ROUTER_KEY`, `COPPER_ROUTER_MODEL`** name the
  OpenAI-compatible router for this run, beating both the cloud's and
  `intelligence.json`'s (reported as source `env`). Unset, nothing changes.
- [docs/headless.md](docs/headless.md): Copper with no display (headless
  weston with pixman, a session D-Bus, the WebKit sandbox in containers), the
  `agent.json` schema, pairing before the first start, and the environment.

### Changed

- A link or pairing code **without `fp=`** is now checked against the public
  certificate authorities (Mozilla's list, built in) with the host name, as
  on the Mac and as docs/cloud.md already said. Before, Linux accepted no
  certificate without a pin. A code with `fp=` is still pinned to exactly
  that certificate, and a self-signed server without one is refused with its
  fingerprint shown.
- Pairing (and single sign-on) adopts the device id in the server's answer,
  so a code minted for a particular device signs in as that device.

### Not yet

- Settings › Cloud has no *Continue with Google* button yet, and opening a
  `copper://cloud/join` link does not open Settings › Cloud yet; use
  `copper cloud sso` and `copper cloud pair`.

## 0.2.0 — 2026-10-16

Big canvases are fast, agents can read them a page at a time, and tabs are
easier to keep: on-screen-only canvas drawing, paged `canvas_read`, Ctrl+T
sections (Open Tabs, History, Search), and Arc-style Saved tabs.

## 0.1.1 — 2026-10-13

The installer refreshes apt package lists on fresh machines.

## 0.1.0 — 2026-10-13

First Linux release.
