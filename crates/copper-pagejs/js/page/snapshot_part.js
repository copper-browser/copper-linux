// from Sources/Search/Fork/MCP/Frames.swift:155 Frames.parts
// One document's part of a snapshot: where the document is (`at`, [] for the
// page) and its snapshot with `prefix` on its refs, and which lines are frames.
({ selector, interactive, limit, prefix }) => ({ at: window.__copper.where(), shot: window.__copper.snapshot(selector, interactive, limit, prefix) })
