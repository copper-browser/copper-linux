// from Sources/Search/Fork/MCP/Tools.swift:738 Tools.evaluate
// Hand the element behind a ref to browser_evaluate, which runs in the page's world: an attribute it takes off again.
({ target, token }) => window.__copper.mark(target, token)
