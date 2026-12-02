//! What the field does with words (Mac `Fork/SearchEngines.swift`,
//! copper-browser/Copper#216, #221).
//!
//! Words go to the engine picked in Settings › General — Google until you
//! pick another, or any address with `%s` where the words go. A few things
//! never reach an engine at all: a sum (`2*21`) is worked out on the spot
//! and Return copies it; `doc.new` or `new doc` opens a blank Google Doc and
//! the other sixteen `.new` shortcuts; `!w paris` (or `paris !w`) searches
//! the site the !bang names, from DuckDuckGo's 200 most used
//! ([`crate::bang_list`]), and any other !bang goes to DuckDuckGo; and Tab
//! after a site (`yt`, `github.com`) puts its !bang in the field. All of it
//! is worked out here: none of it is asked of anyone before Return.

use std::borrow::Cow;
use std::sync::LazyLock;

use url::Url;

/// One search engine: where the words go, and where its completions for
/// `Ctrl+T`'s card come from (OpenSearch's `["words", ["completion", …]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchEngine {
    /// Stable id stored in settings (`google`, `duckduckgo`, …, `custom`).
    pub id: &'static str,
    pub name: Cow<'static, str>,
    /// The search address, `%s` where the words go.
    pub template: Cow<'static, str>,
    /// Its completions, `%s` where the words go; `None` asks no one.
    pub suggest: Option<&'static str>,
}

const fn engine(
    id: &'static str,
    name: &'static str,
    template: &'static str,
    suggest: Option<&'static str>,
) -> SearchEngine {
    SearchEngine {
        id,
        name: Cow::Borrowed(name),
        template: Cow::Borrowed(template),
        suggest,
    }
}

/// The built-in engines, in the Mac's order (`SearchEngines.builtIn`).
pub static ENGINES: [SearchEngine; 7] = [
    engine(
        "google",
        "Google",
        "https://www.google.com/search?q=%s",
        Some(
            "https://suggestqueries.google.com/complete/search?client=firefox&ie=utf-8&oe=utf-8&q=%s",
        ),
    ),
    engine(
        "duckduckgo",
        "DuckDuckGo",
        "https://duckduckgo.com/?q=%s",
        Some("https://duckduckgo.com/ac/?q=%s&type=list"),
    ),
    engine(
        "bing",
        "Bing",
        "https://www.bing.com/search?q=%s",
        Some("https://api.bing.com/osjson.aspx?query=%s"),
    ),
    engine(
        "kagi",
        "Kagi",
        "https://kagi.com/search?q=%s",
        Some("https://kagi.com/api/autosuggest?q=%s"),
    ),
    engine(
        "perplexity",
        "Perplexity",
        "https://www.perplexity.ai/search?q=%s",
        None,
    ),
    engine(
        "ecosia",
        "Ecosia",
        "https://www.ecosia.org/search?q=%s",
        Some("https://ac.ecosia.org/autocomplete?q=%s&type=list"),
    ),
    engine(
        "brave",
        "Brave Search",
        "https://search.brave.com/search?q=%s",
        Some("https://search.brave.com/api/suggest?q=%s"),
    ),
];

/// The id that picks [`custom`] (`search.engine = "custom"`).
pub const CUSTOM: &str = "custom";

impl SearchEngine {
    /// The built-in engine with this id, or Google.
    pub fn by_id(id: &str) -> &'static SearchEngine {
        ENGINES.iter().find(|e| e.id == id).unwrap_or(&ENGINES[0])
    }

    /// The engine words go to for these settings values (`SearchEngines.current`):
    /// a custom address that isn't a usable one falls back to Google rather
    /// than to nowhere.
    pub fn current(id: Option<&str>, custom_template: Option<&str>) -> SearchEngine {
        let id = id.unwrap_or("google");
        if id == CUSTOM
            && let Some(engine) = custom_template.and_then(custom)
        {
            return engine;
        }
        Self::by_id(id).clone()
    }

    /// The results page for `text`, or `None` for blank text.
    pub fn url_for(&self, text: &str) -> Option<Url> {
        let words = text.trim();
        if words.is_empty() {
            return None;
        }
        fill(&self.template, words)
    }
}

/// A custom engine from its address, named by its host. `None` unless it is
/// http(s), has a host, and has `%s` outside the host: the words never
/// choose which site they go to (`SearchEngines.custom`).
pub fn custom(template: &str) -> Option<SearchEngine> {
    let template = template.trim();
    if !template.contains("%s") {
        return None;
    }
    let one = Url::parse(&template.replace("%s", "a")).ok()?;
    let other = Url::parse(&template.replace("%s", "b")).ok()?;
    if !matches!(one.scheme(), "http" | "https") {
        return None;
    }
    let host = one.host_str().filter(|h| !h.is_empty())?;
    if Some(host) != other.host_str() {
        return None;
    }
    Some(SearchEngine {
        id: CUSTOM,
        name: Cow::Owned(host.strip_prefix("www.").unwrap_or(host).to_string()),
        template: Cow::Owned(template.to_string()),
        suggest: None,
    })
}

/// `template` with the words in place of `%s`, escaped as a query string
/// needs them — the plus sign included, or it arrives as a space.
pub fn fill(template: &str, words: &str) -> Option<Url> {
    Url::parse(&template.replace("%s", &crate::address::query_escape(words))).ok()
}

/// Words, said as a search: where they go, who answers, and the row's
/// wording (`SearchEngines.search`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub url: Url,
    pub name: String,
    pub label: String,
}

/// A !bang goes to its site; anything else to `engine`.
pub fn search(text: &str, engine: &SearchEngine) -> Option<Found> {
    let words = text.trim();
    if words.is_empty() {
        return None;
    }
    if let Some(bang) = bangs::resolve(words) {
        return Some(bang);
    }
    Some(Found {
        url: engine.url_for(words)?,
        name: engine.name.to_string(),
        label: format!("Search {} for \u{201C}{words}\u{201D}", engine.name),
    })
}

/// True when the field's text is answered here — a sum, a `.new`, a !bang,
/// a site Tab would search — so no engine is asked to complete it.
pub fn local(text: &str) -> bool {
    calculator::answer(text).is_some()
        || quick_new::find(text, false).is_some()
        || bangs::resolve(text).is_some()
        || bangs::keyword(text).is_some()
}

/// Where completions of `needle` are asked for while you type; `None` asks
/// no one: suggestions off (`on`), an engine without them, a command
/// (`/`), an address with its scheme, or words worked out here
/// (`SearchEngines.suggestURL`).
pub fn suggest_url(needle: &str, engine: &SearchEngine, on: bool) -> Option<Url> {
    if !on || needle.starts_with('/') || needle.contains("://") || local(needle) {
        return None;
    }
    fill(engine.suggest?, needle)
}

/// `["query", ["completion", …], …]`, as Firefox's search box is sent
/// (OpenSearch; `Launcher.parse`). Latin-1 when it isn't UTF-8.
pub fn parse_suggestions(data: &[u8]) -> Option<Vec<String>> {
    let body: serde_json::Value = serde_json::from_slice(data).ok().or_else(|| {
        let latin: String = data.iter().map(|&b| char::from(b)).collect();
        serde_json::from_str(&latin).ok()
    })?;
    let list = body.as_array().filter(|a| a.len() > 1)?[1].as_array()?;
    list.iter()
        .map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// What leads the card and the field's list for a sum or a `.new`
/// shortcut (`SearchEngines.answer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// `2*21` = `42`; Return copies the value.
    Sum { expression: String, value: String },
    /// `doc.new`: the page it opens.
    New {
        title: &'static str,
        url: &'static str,
    },
}

impl Answer {
    /// The row's words: `2*21 = 42`, `New Google Doc`.
    pub fn title(&self) -> String {
        match self {
            Answer::Sum { expression, value } => format!("{expression} = {value}"),
            Answer::New { title, .. } => (*title).to_string(),
        }
    }
}

/// A sum or a `.new` shortcut for `text`; `None` for anything else.
pub fn answer(text: &str) -> Option<Answer> {
    if let Some((expression, value)) = calculator::answer(text) {
        return Some(Answer::Sum { expression, value });
    }
    quick_new::find(text, false).map(|(title, url)| Answer::New { title, url })
}

// MARK: - !bangs

/// DuckDuckGo's !bangs: `!w paris` or `paris !w`. The 200 most used ship in
/// Copper; the rest go to DuckDuckGo as typed, which answers all ~13,000.
pub mod bangs {
    use super::{ENGINES, Found, LazyLock, fill};
    use url::Url;

    /// One bundled !bang.
    #[derive(Debug, Clone)]
    pub struct Bang {
        pub trigger: &'static str,
        pub name: &'static str,
        /// `%s` where the words go.
        pub template: &'static str,
        /// The site's own host, without `www.`.
        pub host: String,
        /// Where a bare `!yt` goes: the template's scheme and host.
        pub home: Option<Url>,
    }

    /// In DuckDuckGo's order of use.
    pub static ORDERED: LazyLock<Vec<Bang>> = LazyLock::new(|| {
        crate::bang_list::BUNDLED
            .iter()
            .map(|&(trigger, name, template)| {
                let site = Url::parse(&template.replace("%s", "q")).ok();
                let full = site
                    .as_ref()
                    .and_then(|s| s.host_str())
                    .unwrap_or_default()
                    .to_string();
                let home = site
                    .as_ref()
                    .and_then(|s| Url::parse(&format!("{}://{full}", s.scheme())).ok());
                Bang {
                    trigger,
                    name,
                    template,
                    host: full.strip_prefix("www.").unwrap_or(&full).to_string(),
                    home,
                }
            })
            .collect()
    });

    /// The bundled bang for `trigger` (the first, if two share one).
    pub fn get(trigger: &str) -> Option<&'static Bang> {
        ORDERED.iter().find(|b| b.trigger == trigger)
    }

    /// A first or last word that is `!` and a trigger. A bare `!yt` opens
    /// the site; an unknown trigger asks DuckDuckGo. `hello!` and
    /// `wow ! nice` are just words.
    pub fn resolve(text: &str) -> Option<Found> {
        let parts: Vec<&str> = text.split_whitespace().collect();
        let is_bang = |w: &&str| w.chars().count() > 1 && w.starts_with('!');
        let (word, rest) = match (parts.first(), parts.last()) {
            (Some(first), _) if is_bang(first) => (*first, &parts[1..]),
            (_, Some(last)) if parts.len() > 1 && is_bang(last) => {
                (*last, &parts[..parts.len() - 1])
            }
            _ => return None,
        };
        let trigger = word[1..].to_lowercase();
        if !trigger
            .chars()
            .all(|c| c.is_alphabetic() || c.is_numeric() || "._-".contains(c))
        {
            return None;
        }
        let words = rest.join(" ");
        let Some(bang) = get(&trigger) else {
            let ddg = &ENGINES[1];
            return Some(Found {
                url: ddg.url_for(text)?,
                name: ddg.name.to_string(),
                label: format!("Search {} for \u{201C}{}\u{201D}", ddg.name, text.trim()),
            });
        };
        if words.is_empty() {
            return Some(Found {
                url: bang.home.clone()?,
                name: bang.name.into(),
                label: format!("Open {}", bang.name),
            });
        }
        Some(Found {
            url: fill(bang.template, &words)?,
            name: bang.name.into(),
            label: format!("Search {} for \u{201C}{words}\u{201D}", bang.name),
        })
    }

    /// Site search: the trigger for what was typed if it names a site — its
    /// trigger (two letters or more: Tab after "w" still completes), its
    /// address (`github.com`, `wikipedia.org`) or its name (`youtube`).
    pub fn keyword(typed: &str) -> Option<&'static str> {
        let mut text = typed.trim().to_lowercase();
        for scheme in ["https://", "http://"] {
            if let Some(rest) = text.strip_prefix(scheme) {
                text = rest.to_string();
            }
        }
        if let Some(rest) = text.strip_prefix("www.") {
            text = rest.to_string();
        }
        if text.ends_with('/') {
            text.pop();
        }
        if text.is_empty() || text.contains(' ') || text.starts_with('!') {
            return None;
        }
        if text.chars().count() >= 2
            && let Some(bang) = get(&text)
        {
            return Some(bang.trigger);
        }
        if text.contains('.') {
            let dotted = format!(".{text}");
            return ORDERED
                .iter()
                .find(|b| b.host == text || b.host.ends_with(&dotted))
                .map(|b| b.trigger);
        }
        if text.chars().count() < 3 {
            return None;
        }
        ORDERED
            .iter()
            .find(|b| b.host.split('.').next() == Some(text.as_str()))
            .map(|b| b.trigger)
    }
}

// MARK: - .new

/// The `.new` shortcuts Ardia's bar knows, by the names you would type:
/// `doc.new` or `new doc`.
pub mod quick_new {
    /// Title, address, names.
    pub const ALL: [(&str, &str, &[&str]); 17] = [
        (
            "New Google Doc",
            "https://docs.new",
            &["doc", "docs", "document"],
        ),
        (
            "New Google Sheet",
            "https://sheets.new",
            &["sheet", "sheets", "spreadsheet"],
        ),
        (
            "New Google Slides",
            "https://slides.new",
            &["slides", "slide", "deck", "presentation"],
        ),
        (
            "New Google Form",
            "https://forms.new",
            &["form", "forms", "survey"],
        ),
        (
            "New Google Calendar Event",
            "https://cal.new",
            &["cal", "calendar", "event", "meeting"],
        ),
        ("New Google Meet", "https://meet.new", &["meet", "call"]),
        ("New Notion Page", "https://notion.new", &["notion", "note"]),
        (
            "New Linear Issue",
            "https://linear.new",
            &["linear", "issue"],
        ),
        ("New Jira Issue", "https://jira.new", &["jira", "ticket"]),
        (
            "New Confluence Page",
            "https://confluence.new",
            &["confluence", "wiki"],
        ),
        ("New GitHub Gist", "https://gist.new", &["gist", "snippet"]),
        (
            "New GitHub Repository",
            "https://repo.new",
            &["repo", "repository"],
        ),
        (
            "New Figma Design",
            "https://figma.new",
            &["figma", "design"],
        ),
        (
            "New FigJam Board",
            "https://figjam.new",
            &["figjam", "whiteboard", "board"],
        ),
        ("New Word Document", "https://word.new", &["word"]),
        (
            "New Excel Workbook",
            "https://excel.new",
            &["excel", "workbook"],
        ),
        (
            "New PowerPoint Presentation",
            "https://powerpoint.new",
            &["powerpoint", "ppt"],
        ),
    ];

    /// `doc.new` (a name, exactly), or `new …` / `create …` with a name or,
    /// unless `exact`, the start of one — a whole name first, so `new issue`
    /// is Linear's, not a guess. Title and address.
    pub fn find(typed: &str, exact: bool) -> Option<(&'static str, &'static str)> {
        let text = typed.trim().to_lowercase();
        let dotted = text.ends_with(".new");
        let name = if dotted {
            text[..text.len() - 4].to_string()
        } else {
            let mut words = text.splitn(2, ' ');
            let (Some(verb), Some(name)) = (words.next(), words.next()) else {
                return None;
            };
            if verb != "new" && verb != "create" {
                return None;
            }
            name.trim().to_string()
        };
        if name.is_empty() {
            return None;
        }
        let hit = ALL
            .iter()
            .find(|e| e.2.contains(&name.as_str()))
            .or_else(|| {
                (!exact && !dotted)
                    .then(|| {
                        ALL.iter()
                            .find(|e| e.2.iter().any(|n| n.starts_with(&name)))
                    })
                    .flatten()
            });
        hit.map(|e| (e.0, e.1))
    }

    /// For Return: a name typed in full (`new doc`, `doc.new`), never the
    /// start of one still being typed.
    pub fn url(typed: &str) -> Option<url::Url> {
        find(typed, true).and_then(|(_, u)| url::Url::parse(u).ok())
    }
}

// MARK: - the calculator

/// Sums typed into the field: + − × ÷ ^, brackets, and % (of the number
/// before it: `50 * 20%` is 10; between two numbers it is the remainder).
/// A small parser of its own: the text is never evaluated as code.
pub mod calculator {
    /// One token.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum Token {
        Number(f64),
        Op(char),
    }

    /// The sum and its value as the row shows it, or `None` when the text is
    /// not a sum: no operator, a date (2026-11-25) or phone number
    /// (1-800-555-0100), a version (1.2.3), words.
    pub fn answer(typed: &str) -> Option<(String, String)> {
        let mut text = typed.trim();
        if let Some(rest) = text.strip_prefix('=') {
            text = rest.trim();
        }
        if let Some(rest) = text.strip_suffix('=') {
            text = rest.trim();
        }
        if text.is_empty()
            || text.chars().count() > 200
            || !text.chars().any(char::is_numeric)
            || is_dashed_digits(text)
        {
            return None;
        }
        let tokens = tokens(text)?;
        // An operator between values: `-5`, `(5)` and `50%` are numbers, not sums.
        let n = tokens.len();
        let has_operator = (1..n.saturating_sub(1)).any(|at| {
            let Token::Op(op) = tokens[at] else {
                return false;
            };
            if !"+-*/^%".contains(op) || tokens[at - 1] == Token::Op('(') {
                return false;
            }
            if let Token::Op(before) = tokens[at - 1]
                && before != ')'
                && before != '%'
            {
                return false;
            }
            if let Token::Op(after) = tokens[at + 1] {
                return after == '(' || after == '-' || after == '+';
            }
            true
        });
        if !has_operator {
            return None;
        }
        let value = Parser {
            tokens: &tokens,
            at: 0,
        }
        .parse()?;
        value.is_finite().then(|| (text.to_string(), format(value)))
    }

    /// `^\d+(-\d+){2,}$`: a date or a phone number.
    fn is_dashed_digits(text: &str) -> bool {
        let parts: Vec<&str> = text.split('-').collect();
        parts.len() >= 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    }

    /// `^\d{1,3}(,\d{3})+(\.\d+)?$`: a number with thousands commas.
    fn is_grouped(run: &str) -> bool {
        let (whole, fraction) = match run.split_once('.') {
            Some((w, f)) => (w, Some(f)),
            None => (run, None),
        };
        if fraction.is_some_and(|f| f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit())) {
            return false;
        }
        let groups: Vec<&str> = whole.split(',').collect();
        groups.len() >= 2
            && (1..=3).contains(&groups[0].len())
            && groups[1..].iter().all(|g| g.len() == 3)
            && groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_digit()))
    }

    pub fn tokens(text: &str) -> Option<Vec<Token>> {
        let chars: Vec<char> = text.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c.is_whitespace() {
                i += 1;
                continue;
            }
            if c.is_ascii_digit() || c == '.' {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_digit() || matches!(chars[i], '.' | ','))
                {
                    i += 1;
                }
                let run: String = chars[start..i].iter().collect();
                // 1,000 is a thousand; 1,2 and a version like 1.2.3 are not numbers.
                if run.contains(',') && !is_grouped(&run) {
                    return None;
                }
                out.push(Token::Number(run.replace(',', "").parse().ok()?));
                continue;
            }
            let op = match c {
                '+' | '-' | '*' | '/' | '^' | '%' | '(' | ')' => c,
                '×' | 'x' | 'X' | '·' => '*',
                '÷' => '/',
                '−' | '–' => '-',
                _ => return None,
            };
            out.push(Token::Op(op));
            i += 1;
        }
        Some(out)
    }

    /// expr := term (± term)* · term := unary ((× ÷ %) unary)* ·
    /// unary := ± unary | power · power := postfix (^ unary)? ·
    /// postfix := primary %* · primary := number | ( expr )
    struct Parser<'a> {
        tokens: &'a [Token],
        at: usize,
    }

    impl Parser<'_> {
        fn parse(mut self) -> Option<f64> {
            let value = self.expr()?;
            (self.at == self.tokens.len()).then_some(value)
        }

        fn peek(&self, offset: usize) -> Option<Token> {
            self.tokens.get(self.at + offset).copied()
        }

        fn is_op(&self, op: char, offset: usize) -> bool {
            self.peek(offset) == Some(Token::Op(op))
        }

        /// A number or a bracket at `offset`: what makes % a remainder
        /// (`10 % 3`) rather than a percent (`20% + 1`).
        fn starts_value(&self, offset: usize) -> bool {
            matches!(
                self.peek(offset),
                Some(Token::Number(_)) | Some(Token::Op('('))
            )
        }

        fn expr(&mut self) -> Option<f64> {
            let mut value = self.term()?;
            while self.is_op('+', 0) || self.is_op('-', 0) {
                let plus = self.is_op('+', 0);
                self.at += 1;
                let rhs = self.term()?;
                value = if plus { value + rhs } else { value - rhs };
            }
            Some(value)
        }

        fn term(&mut self) -> Option<f64> {
            let mut value = self.unary()?;
            loop {
                let op = match self.peek(0) {
                    Some(Token::Op(op @ ('*' | '/'))) => op,
                    Some(Token::Op('%')) if self.starts_value(1) => '%',
                    _ => return Some(value),
                };
                self.at += 1;
                let rhs = self.unary()?;
                match op {
                    '*' => value *= rhs,
                    '/' => value /= rhs,
                    _ => value %= rhs,
                }
            }
        }

        fn unary(&mut self) -> Option<f64> {
            if self.is_op('-', 0) {
                self.at += 1;
                return self.unary().map(|v| -v);
            }
            if self.is_op('+', 0) {
                self.at += 1;
                return self.unary();
            }
            self.power()
        }

        fn power(&mut self) -> Option<f64> {
            let base = self.postfix()?;
            if !self.is_op('^', 0) {
                return Some(base);
            }
            self.at += 1;
            self.unary().map(|e| base.powf(e))
        }

        fn postfix(&mut self) -> Option<f64> {
            let mut value = self.primary()?;
            while self.is_op('%', 0) && !self.starts_value(1) {
                self.at += 1;
                value /= 100.0;
            }
            Some(value)
        }

        fn primary(&mut self) -> Option<f64> {
            match self.peek(0)? {
                Token::Number(n) => {
                    self.at += 1;
                    Some(n)
                }
                Token::Op('(') => {
                    self.at += 1;
                    let value = self.expr()?;
                    if !self.is_op(')', 0) {
                        return None;
                    }
                    self.at += 1;
                    Some(value)
                }
                Token::Op(_) => None,
            }
        }
    }

    /// Twelve significant digits, no trailing zeros (C's `%.12g`): 0.1+0.2
    /// is 0.3.
    pub fn format(value: f64) -> String {
        if value == 0.0 {
            return "0".into();
        }
        let sci = format!("{value:.11e}");
        let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        let trim = |s: &str| -> String {
            if s.contains('.') {
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            } else {
                s.to_string()
            }
        };
        if !(-4..12).contains(&exp) {
            let sign = if exp < 0 { '-' } else { '+' };
            return format!("{}e{sign}{:02}", trim(mantissa), exp.abs());
        }
        let decimals = (11 - exp).max(0) as usize;
        let text = trim(&format!("{value:.decimals$}"));
        if text == "-0" { "0".into() } else { text }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // MARK: - engines

    #[test]
    fn every_built_in_engine_fills_its_template_with_escaped_words() {
        for engine in &ENGINES {
            let url = engine.url_for("c++ & cats").unwrap().to_string();
            assert!(
                url.contains("c%2B%2B%20%26%20cats"),
                "{}: {url}",
                engine.name
            );
            assert!(url.starts_with("https://"));
        }
        let names: Vec<&str> = ENGINES.iter().map(|e| &*e.name).collect();
        assert_eq!(
            names,
            [
                "Google",
                "DuckDuckGo",
                "Bing",
                "Kagi",
                "Perplexity",
                "Ecosia",
                "Brave Search"
            ]
        );
    }

    #[test]
    fn a_custom_engine_needs_http_a_host_and_the_words_outside_it() {
        assert_eq!(
            custom("https://search.example.com/?q=%s").unwrap().name,
            "search.example.com"
        );
        assert_eq!(
            custom("https://www.example.com/find/%s").unwrap().name,
            "example.com"
        );
        assert!(custom("https://example.com/?q=").is_none()); // no %s
        assert!(custom("https://%s.example.com/").is_none()); // the words would pick the site
        assert!(custom("javascript:alert(%s)").is_none());
        assert!(custom("file:///tmp/%s").is_none());
    }

    #[test]
    fn the_current_engine_falls_back_to_google() {
        assert_eq!(SearchEngine::current(None, None).id, "google");
        assert_eq!(SearchEngine::current(Some("kagi"), None).id, "kagi");
        assert_eq!(SearchEngine::current(Some("startpage"), None).id, "google");
        assert_eq!(
            SearchEngine::current(Some("custom"), Some("nope")).id,
            "google"
        );
        let c = SearchEngine::current(Some("custom"), Some(" https://e.example/?q=%s "));
        assert_eq!((c.id, &*c.name), ("custom", "e.example"));
        assert_eq!(
            c.url_for("a b").unwrap().as_str(),
            "https://e.example/?q=a%20b"
        );
        assert!(c.suggest.is_none());
    }

    // MARK: - calculator

    #[test]
    fn sums_are_worked_out() {
        let cases = [
            ("2*21", "42"),
            ("2 × 21", "42"),
            ("1920x1080", "2073600"),
            ("10/4", "2.5"),
            ("7 ÷ 2", "3.5"),
            ("2^10", "1024"),
            ("-2^2", "-4"),
            ("(1+2)*3", "9"),
            ("1 + 2 * 3", "7"),
            ("0.1+0.2", "0.3"),
            ("50 * 20%", "10"),
            ("200 + 10%", "200.1"),
            ("20% + 1", "1.2"),
            ("50 * 20% + 1", "11"),
            ("10 % 3", "1"),
            ("1,000 * 3", "3000"),
            ("= 6/3", "2"),
            ("6/3 =", "2"),
            ("2 − 3", "-1"),
        ];
        for (typed, value) in cases {
            assert_eq!(
                calculator::answer(typed).map(|a| a.1).as_deref(),
                Some(value),
                "{typed}"
            );
        }
    }

    #[test]
    fn things_that_are_not_sums_are_left_alone() {
        for typed in [
            "42",
            "-5",
            "(5)",
            "50%",
            "-(5)",
            "2026-11-25",
            "1-800-555-0100",
            "1.2.3",
            "192.168.1.1",
            "localhost:3000",
            "github.com",
            "hello 2+2",
            "1/0",
            "2*",
            "(1+2",
            "1,2+3",
            "",
            "x",
            "cats",
            "! 1",
            "1 2",
        ] {
            assert!(calculator::answer(typed).is_none(), "{typed}");
        }
    }

    #[test]
    fn twelve_significant_digits() {
        assert_eq!(calculator::format(1.0 / 3.0), "0.333333333333");
        assert_eq!(calculator::format(1e15), "1e+15");
        assert_eq!(calculator::format(0.00001), "1e-05");
        assert_eq!(calculator::format(-0.0), "0");
        assert_eq!(calculator::format(123456789012.0), "123456789012");
    }

    #[test]
    fn a_sum_row_copies_its_value() {
        let row = answer("2*21").unwrap();
        assert_eq!(row.title(), "2*21 = 42");
        assert_eq!(
            row,
            Answer::Sum {
                expression: "2*21".into(),
                value: "42".into()
            }
        );
        assert_eq!(answer("doc.new").unwrap().title(), "New Google Doc");
        assert!(answer("cats").is_none());
    }

    // MARK: - .new

    #[test]
    fn dot_new_shortcuts_and_new_phrases() {
        use quick_new::{ALL, find, url};
        assert_eq!(ALL.len(), 17);
        assert_eq!(find("doc.new", false).unwrap().1, "https://docs.new");
        assert_eq!(find("Sheet.new", false).unwrap().0, "New Google Sheet");
        assert_eq!(find("new doc", false).unwrap().1, "https://docs.new");
        assert_eq!(find("create figma", false).unwrap().1, "https://figma.new");
        assert_eq!(find("new issue", false).unwrap().1, "https://linear.new"); // a whole name before a prefix
        assert_eq!(find("new sli", false).unwrap().1, "https://slides.new"); // the start of one, while typing
        assert!(url("new sli").is_none()); // but Return wants it whole
        assert_eq!(url("new slides").unwrap().as_str(), "https://slides.new/");
        assert_eq!(url("cal.new").unwrap().as_str(), "https://cal.new/");
        assert!(find("new york", false).is_none());
        assert!(find("news", false).is_none());
        assert!(find("foo.new", false).is_none()); // a .new site we don't know is still an address
        let g = SearchEngine::by_id("google");
        assert_eq!(
            crate::address::destination("doc.new", g).unwrap().as_str(),
            "https://docs.new/"
        );
        assert_eq!(
            crate::address::destination("foo.new", g).unwrap().as_str(),
            "https://foo.new/"
        );
    }

    // MARK: - !bangs

    #[test]
    fn the_bundled_bangs_are_the_most_used_ones() {
        assert_eq!(crate::bang_list::BUNDLED.len(), 200);
        for trigger in ["g", "yt", "w", "gh", "a", "r", "maps", "imdb", "npm", "mdn"] {
            assert!(bangs::get(trigger).is_some(), "!{trigger}");
        }
        // Every template keeps the words out of its host, and opens a page.
        for bang in bangs::ORDERED.iter() {
            assert!(
                !bang.host.is_empty() && !bang.host.contains("%s"),
                "!{}",
                bang.trigger
            );
            assert!(fill(bang.template, "a b").is_some(), "!{}", bang.trigger);
        }
    }

    #[test]
    fn a_bang_first_or_last_searches_its_site() {
        let first = bangs::resolve("!w paris").unwrap();
        assert_eq!(
            first.url.as_str(),
            "https://en.wikipedia.org/wiki/Special:Search?search=paris"
        );
        assert_eq!(first.label, "Search Wikipedia for \u{201C}paris\u{201D}");
        assert_eq!(bangs::resolve("paris !W").unwrap().url, first.url);
        // The Mac's URL says `https://www.youtube.com`; a parsed URL has its `/`.
        assert_eq!(
            bangs::resolve("!yt").unwrap().url.as_str(),
            "https://www.youtube.com/"
        );
        assert_eq!(bangs::resolve("!yt").unwrap().label, "Open YouTube");
        assert!(
            bangs::resolve("!gh copper browser")
                .unwrap()
                .url
                .as_str()
                .starts_with("https://github.com/search")
        );
        // Not bangs: words that happen to hold a "!".
        for typed in ["hello!", "wow ! nice", "!", "!!! now", "cats"] {
            assert!(bangs::resolve(typed).is_none(), "{typed}");
        }
    }

    #[test]
    fn an_unknown_bang_is_left_to_duckduckgo() {
        let ddg = bangs::resolve("!zzqqx cats").unwrap();
        assert_eq!(
            ddg.url.as_str(),
            "https://duckduckgo.com/?q=%21zzqqx%20cats"
        );
        assert_eq!(ddg.name, "DuckDuckGo");
    }

    #[test]
    fn a_search_is_the_bang_or_the_engine() {
        let bing = SearchEngine::by_id("bing");
        let found = search("  cats ", bing).unwrap();
        assert_eq!(found.url.as_str(), "https://www.bing.com/search?q=cats");
        assert_eq!(found.label, "Search Bing for \u{201C}cats\u{201D}");
        assert_eq!(search("!w paris", bing).unwrap().name, "Wikipedia");
        assert!(search("  ", bing).is_none());
    }

    #[test]
    fn site_keywords_for_tab() {
        use bangs::keyword;
        assert_eq!(keyword("yt"), Some("yt"));
        assert_eq!(keyword("YouTube"), Some("youtube"));
        assert_eq!(keyword("youtube.com"), Some("yt"));
        assert_eq!(keyword("https://www.github.com/"), Some("gh"));
        assert_eq!(keyword("wikipedia.org"), Some("w"));
        assert!(matches!(keyword("reddit"), Some("r" | "reddit")));
        assert_eq!(keyword("w"), None); // one letter: Tab still completes
        assert_eq!(keyword("com"), None);
        assert_eq!(keyword("cats and dogs"), None);
        assert_eq!(keyword("!yt"), None);
        assert_eq!(keyword("zzqqx.example"), None);
    }

    #[test]
    fn local_answers_are_never_sent_for_completion() {
        for typed in [
            "2*21",
            "doc.new",
            "new doc",
            "!w paris",
            "!yt ",
            "yt",
            "github.com",
        ] {
            assert!(local(typed), "{typed}");
        }
        for typed in ["cats", "copper browser", "new york"] {
            assert!(!local(typed), "{typed}");
        }
    }

    // Search suggestions: on by default; off, nothing is asked while you type.
    #[test]
    fn the_suggestions_switch_stops_every_ask() {
        let google = SearchEngine::by_id("google");
        let url = suggest_url("copper browser", google, true)
            .unwrap()
            .to_string();
        assert!(url.contains("copper%20browser"), "{url}");
        assert!(url.starts_with(google.suggest.unwrap().split("%s").next().unwrap()));
        for typed in ["2*21", "!w paris", "/history", "https://x.com/a"] {
            assert!(suggest_url(typed, google, true).is_none(), "{typed}");
        }
        for typed in [
            "c",
            "ca",
            "cats",
            "copper browser",
            "new york",
            "what is my ip",
        ] {
            assert!(suggest_url(typed, google, false).is_none(), "{typed}");
        }
        // An engine with none asks no one.
        assert!(suggest_url("cats", SearchEngine::by_id("perplexity"), true).is_none());
    }

    #[test]
    fn opensearch_answers_parse() {
        assert_eq!(
            parse_suggestions(br#"["cat",["cats","cat food"]]"#).unwrap(),
            ["cats", "cat food"]
        );
        assert_eq!(
            parse_suggestions(b"[\"caf\",[\"caf\xe9\"]]").unwrap(),
            ["caf\u{e9}"]
        );
        assert!(parse_suggestions(br#"["cat"]"#).is_none());
        assert!(parse_suggestions(br#"["cat",[1]]"#).is_none());
        assert!(parse_suggestions(b"nope").is_none());
    }
}
