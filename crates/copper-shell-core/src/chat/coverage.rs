//! The coverage loop's counting (Mac: `Fork/Agent/Coverage.swift`, used by
//! `Agent.cover`): a question that asks for a JSON answer of rows — a fenced
//! template like `{"rows": [{"name": …, "value": …, "source": …}]}` — is
//! checked after the draft answer. Asked rows × fields are counted against
//! the ones filled AND backed by a page loaded in this run; the rows still
//! short are asked again, a batch at a time, in fresh helper conversations,
//! and their rows merged in where they cover more. Without such a template
//! nothing here runs.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

/// What a rows-of-JSON question asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub list: String,
    /// The row's fields in the template's order; `key` names the row.
    pub fields: Vec<String>,
    pub key: String,
    /// The field holding the row's source page, if the template has one.
    pub url: Option<String>,
    /// "(N entries" in the question.
    pub n: Option<usize>,
    /// The N names the question lists, when it lists exactly N.
    pub names: Option<Vec<String>>,
}

/// Where the rows stand: covered fields of all asked, and which rows are short.
#[derive(Clone, Debug, PartialEq)]
pub struct Count {
    pub ratio: f64,
    pub done: usize,
    pub asked: usize,
    pub missing: Vec<String>,
    /// Rows still to find when the question asks for N and names none.
    pub short: usize,
}

pub type Row = Map<String, Value>;

/// The rows by the name they answer, and that order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub order: Vec<String>,
    pub rows: HashMap<String, Row>,
}

/// Values that say "no value".
pub const EMPTY: [&str; 11] = [
    "",
    "notshown",
    "none",
    "na",
    "n/a",
    "unknown",
    "null",
    "-",
    "notfound",
    "notavailable",
    "notlisted",
];

static FENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)```(?:json)?\s*(\{.*?\})\s*```").unwrap());

fn is_empty_word(s: &str) -> bool {
    EMPTY.contains(&s)
}

// -- words ---------------------------------------------------------------------

/// Lowercase, ASCII letters and digits only.
// shortcut: NFKD is approximated by folding Latin-1 accented letters (é → e);
// other compatibility forms (ligatures, fullwidth) drop out. Upgrade with
// unicode-normalization if names in other scripts need to match.
pub fn norm(value: &Value) -> String {
    norm_str(&string(value))
}

fn norm_str(s: &str) -> String {
    const FROM: &str = "ÀÁÂÃÄÅàáâãäåÇçÈÉÊËèéêëÌÍÎÏìíîïÑñÒÓÔÕÖØòóôõöøÙÚÛÜùúûüÝýÿ";
    const TO: &str = "AAAAAAaaaaaaCcEEEEeeeeIIIIiiiiNnOOOOOOooooooUUUUuuuuYyy";
    s.chars()
        .map(|c| {
            FROM.chars()
                .position(|f| f == c)
                .map_or(c, |i| TO.as_bytes()[i] as char)
        })
        .flat_map(char::to_lowercase)
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// A value as the Mac's `String(describing:)` reads it: null is empty, a
/// bool is 1 or 0.
fn string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "1" } else { "0" }.into(),
        other => other.to_string(),
    }
}

fn get<'a>(row: &'a Row, key: &str) -> &'a Value {
    row.get(key).unwrap_or(&Value::Null)
}

/// A real value: not empty, not "not shown"; an object or list holding one.
pub fn filled(value: &Value) -> bool {
    match value {
        Value::Object(m) => m.values().any(filled),
        Value::Array(l) => l.iter().any(filled),
        _ => {
            let raw = string(value).trim().to_lowercase();
            !is_empty_word(&norm(value)) && !is_empty_word(&raw)
        }
    }
}

/// An address as pages are compared: no scheme, www, fragment or trailing slash; host lowercased.
pub fn canon(url: &str) -> String {
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^https?://(www\.)?").unwrap());
    let u = url.trim();
    let u = u.split('#').next().unwrap_or("");
    let u = SCHEME.replace(u, "");
    let (host, path) = u.split_once('/').unwrap_or((&u, ""));
    let out = format!("{}/{path}", host.to_lowercase());
    out.trim_end_matches('/').to_string()
}

// -- the question ----------------------------------------------------------------

/// A JSON document in a fenced block, with its raw text and where the block is.
struct Block {
    json: Map<String, Value>,
    raw: String,
    range: std::ops::Range<usize>,
}

/// The JSON documents in fenced blocks, last first.
fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = FENCE
        .captures_iter(text)
        .filter_map(|c| {
            let raw = c.get(1)?.as_str();
            let Ok(Value::Object(json)) = serde_json::from_str(raw) else {
                return None;
            };
            Some(Block {
                json,
                raw: raw.to_string(),
                range: c.get(0)?.range(),
            })
        })
        .collect();
    out.reverse();
    out
}

/// The row template's fields in the order the question wrote them.
fn ordered(row: &Row, raw: &str) -> Vec<String> {
    let at = |key: &str| {
        let quoted = serde_json::to_string(key).unwrap_or_default();
        Regex::new(&format!(r"{}\s*:", regex::escape(&quoted)))
            .ok()
            .and_then(|r| r.find(raw))
            .map_or(usize::MAX, |m| m.start())
    };
    let mut keys: Vec<(usize, String)> = row.keys().map(|k| (at(k), k.clone())).collect();
    keys.sort();
    keys.into_iter().map(|(_, k)| k).collect()
}

fn names(question: &str, n: usize) -> Option<Vec<String>> {
    static PATTERN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r":\s*([^:]+?)\.(?:\s|$)").unwrap());
    static LEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(and|or)\s+").unwrap());
    for c in PATTERN.captures_iter(question) {
        let segment = c[1].trim();
        for sep in [";", ","] {
            let parts: Vec<String> = segment
                .split(sep)
                .map(|p| LEAD.replace(p.trim(), "").into_owned())
                .filter(|p| !p.is_empty())
                .collect();
            if parts.len() == n && parts.iter().all(|p| p.chars().count() <= 80) {
                return Some(parts);
            }
        }
    }
    None
}

fn first_int(pattern: &str, text: &str) -> Option<usize> {
    let m = Regex::new(pattern).ok()?.find(text)?;
    m.as_str()
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

/// The question's rows template, or `None` when it asks for no rows of JSON.
pub fn spec(question: &str) -> Option<Spec> {
    for block in blocks(question) {
        // A Map iterates sorted by key, as the Mac sorts it.
        for (list, value) in &block.json {
            let Some(Value::Object(row)) = value.as_array().and_then(|r| r.first()) else {
                continue;
            };
            if row.is_empty() {
                continue;
            }
            let fields = ordered(row, &block.raw);
            let url = fields
                .iter()
                .find(|f| ["source", "url", "sourceurl"].contains(&norm_str(f).as_str()))
                .or_else(|| {
                    fields
                        .iter()
                        .rev()
                        .find(|f| string(get(row, f)).starts_with("http"))
                })
                .cloned();
            let n = first_int(r"\((\d+) entries", question)
                .or_else(|| first_int(r"\b(\d+) entries\b", question));
            return Some(Spec {
                list: list.clone(),
                key: fields[0].clone(),
                fields,
                url,
                n,
                names: n.and_then(|n| names(question, n)),
            });
        }
    }
    None
}

// -- an answer's rows ----------------------------------------------------------------

/// The reply's rows: its last JSON block's list (the spec's, else its first list of objects).
pub fn rows(reply: &str, spec: &Spec) -> Vec<Row> {
    let Some(doc) = blocks(reply).into_iter().next().map(|b| b.json) else {
        return Vec::new();
    };
    let list = doc
        .get(&spec.list)
        .and_then(Value::as_array)
        .or_else(|| doc.values().find_map(Value::as_array));
    list.into_iter()
        .flatten()
        .filter_map(|v| v.as_object().cloned())
        .collect()
}

fn variants(value: &Value) -> HashSet<String> {
    let s = string(value);
    let mut out: HashSet<String> = [
        norm_str(&s),
        norm_str(s.split(',').next().unwrap_or("")),
        norm_str(s.split('(').next().unwrap_or("")),
    ]
    .into();
    let the: Vec<String> = out
        .iter()
        .filter_map(|v| v.strip_prefix("the").map(str::to_string))
        .collect();
    out.extend(the);
    out.remove("");
    out
}

/// The spec fitted to the draft's rows: the key is the first field whose
/// values all differ (a year shared by rows is no key); the names go when
/// fewer than half the rows name one (they listed fields, not rows).
pub fn fit(spec: &Spec, draft: &[Row]) -> Spec {
    let mut spec = spec.clone();
    if draft.len() >= 2 {
        for field in &spec.fields {
            let values: Vec<String> = draft
                .iter()
                .filter_map(|row| {
                    let v = get(row, field);
                    (!(v.is_object() || v.is_array() || !filled(v))).then(|| norm(v))
                })
                .collect();
            let unique: HashSet<&String> = values.iter().collect();
            if values.len() == draft.len() && unique.len() == values.len() {
                spec.key = field.clone();
                break;
            }
        }
    }
    if spec.names.is_some()
        && !draft.is_empty()
        && 2 * draft.iter().filter(|r| which(r, &spec).is_some()).count() < draft.len()
    {
        spec.names = None;
    }
    spec
}

/// The asked name a row is about (names known), else its key value; `None` if none.
pub fn which(row: &Row, spec: &Spec) -> Option<String> {
    let Some(names) = &spec.names else {
        let k = norm(get(row, &spec.key));
        return (!k.is_empty()).then_some(k);
    };
    let got = variants(get(row, &spec.key));
    names
        .iter()
        .find(|n| !got.is_disjoint(&variants(&Value::String((*n).clone()))))
        .cloned()
}

/// A row's covered fields: the filled ones, when its source was loaded (or
/// the template has no source field); an unbacked row counts its name only.
pub fn done(row: Option<&Row>, spec: &Spec, loaded: &HashSet<String>) -> usize {
    let Some(row) = row else { return 0 };
    if let Some(url) = &spec.url
        && !loaded.contains(&canon(&string(get(row, url))))
    {
        return usize::from(filled(get(row, &spec.key)));
    }
    spec.fields.iter().filter(|f| filled(get(row, f))).count()
}

/// The rows by the name they answer, in asked order (names known) or reply order.
pub fn table(rows: &[Row], spec: &Spec) -> Table {
    let mut t = Table::default();
    for row in rows {
        let Some(k) = which(row, spec) else { continue };
        if t.rows.contains_key(&k) {
            continue;
        }
        t.order.push(k.clone());
        t.rows.insert(k, row.clone());
    }
    if let Some(names) = &spec.names {
        t.order = names
            .iter()
            .filter(|n| t.rows.contains_key(*n))
            .cloned()
            .collect();
    }
    t
}

pub fn count(table: &Table, spec: &Spec, loaded: &HashSet<String>) -> Count {
    let nf = spec.fields.len();
    let names = spec.names.as_ref().unwrap_or(&table.order);
    let n = spec.n.unwrap_or(0).max(names.len()).max(table.order.len());
    let done_of = |k: &String| done(table.rows.get(k), spec, loaded);
    let got: usize = names.iter().map(done_of).sum();
    let missing = names.iter().filter(|k| done_of(k) < nf).cloned().collect();
    let short = if spec.names.is_none() {
        spec.n.unwrap_or(0).saturating_sub(table.order.len())
    } else {
        0
    };
    let ratio = if n == 0 {
        1.0
    } else {
        (got as f64 / (n * nf) as f64 * 10_000.0).round() / 10_000.0
    };
    Count {
        ratio,
        done: got,
        asked: n * nf,
        missing,
        short,
    }
}

pub fn batches<T: Clone>(items: &[T], size: usize) -> Vec<Vec<T>> {
    items.chunks(size.max(1)).map(<[T]>::to_vec).collect()
}

fn label(k: &str, table: &Table, spec: &Spec) -> String {
    if spec.names.is_some() {
        return k.to_string();
    }
    table
        .rows
        .get(k)
        .map_or_else(|| k.to_string(), |r| string(get(r, &spec.key)))
}

/// A helper's question: the whole task for context, then only these rows,
/// what the draft has for them, and the reply's shape.
pub fn batch_prompt(
    task: &str,
    spec: &Spec,
    items: &[String],
    table: &Table,
    short: usize,
) -> String {
    let have: Vec<Row> = items
        .iter()
        .filter_map(|k| table.rows.get(k).cloned())
        .collect();
    let names: Vec<String> = items.iter().map(|k| label(k, table, spec)).collect();
    let extra = if short > 0 {
        let known: Vec<String> = table.order.iter().map(|k| label(k, table, spec)).collect();
        format!(
            " Also find up to {short} more entries the task asks for that are not among: {}.",
            known.join("; ")
        )
    } else {
        String::new()
    };
    let gaps = if have.is_empty() {
        String::new()
    } else {
        format!(
            "\nWhat an earlier pass has for them (fields \"not shown\" or missing, or a source page that was not loaded, still need a page):\n```json\n{}\n```",
            json(&have, spec)
        )
    };
    let what = if items.is_empty() {
        extra.trim().replace("Also find", "Find")
    } else {
        format!(
            "Do the task above for ONLY these {} entries: {}.{extra}",
            items.len(),
            names.join("; ")
        )
    };
    format!(
        "{task}\n\n---\nThis is one batch of a larger job; other workers do the other entries. {what}{gaps}\n\
         For each entry, load its own page on the site the task requires and fill every field from that page. Go straight to the \
         official site when you know or can guess its address; if a search engine blocks you or its results are unusable, use another \
         engine or open the official address directly. Write \"not shown\" only after you loaded that entry's own page and it does \
         not show the value. Do every entry in this batch before you answer.\n\
         End your reply with one JSON code block {{\"{}\": [...]}} with only these entries, in this order, each in the \
         exact row shape the task asks for.",
        spec.list
    )
}

/// Merges a helper's rows: one replaces the row for its name when it covers
/// more. `items` are the names it may change (a new row may come in when
/// the question names none). How many rows got better.
pub fn absorb(
    table: &mut Table,
    rows: &[Row],
    spec: &Spec,
    loaded: &HashSet<String>,
    items: Option<&HashSet<String>>,
) -> usize {
    let mut better = 0;
    for row in rows {
        let Some(k) = which(row, spec) else { continue };
        if let Some(items) = items
            && !items.contains(&k)
            && (spec.names.is_some() || table.rows.contains_key(&k))
        {
            continue;
        }
        if done(Some(row), spec, loaded) <= done(table.rows.get(&k), spec, loaded) {
            continue;
        }
        if !table.rows.contains_key(&k) && spec.names.is_none() {
            table.order.push(k.clone());
        }
        table.rows.insert(k, row.clone());
        better += 1;
    }
    if let Some(names) = &spec.names {
        table.order = names
            .iter()
            .filter(|n| table.rows.contains_key(*n))
            .cloned()
            .collect();
    }
    better
}

/// The reply with its last JSON block's rows replaced by the merged ones
/// (other keys kept); a reply without a block gets one at its end.
pub fn render(reply: &str, spec: &Spec, table: &Table) -> String {
    let found = blocks(reply).into_iter().next();
    let mut doc = found.as_ref().map(|b| b.json.clone()).unwrap_or_default();
    doc.remove(&spec.list);
    let rest: String = doc
        .iter()
        .map(|(k, v)| format!(", {}: {}", quote(k), value(v)))
        .collect();
    let rows: Vec<Row> = table
        .order
        .iter()
        .filter_map(|k| table.rows.get(k).cloned())
        .collect();
    let block = format!(
        "```json\n{{{}: {}{rest}}}\n```",
        quote(&spec.list),
        json(&rows, spec)
    );
    match found {
        None => format!("{}\n\n{block}", reply.trim()),
        Some(b) => format!(
            "{}{block}{}",
            &reply[..b.range.start],
            &reply[b.range.end..]
        ),
    }
}

/// Rows as JSON, each one's fields in the template's order.
fn json(rows: &[Row], spec: &Spec) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|row| {
            let mut keys: Vec<&String> = spec
                .fields
                .iter()
                .filter(|f| row.contains_key(*f))
                .collect();
            let mut others: Vec<&String> =
                row.keys().filter(|k| !spec.fields.contains(k)).collect();
            others.sort();
            keys.extend(others);
            let parts: Vec<String> = keys
                .iter()
                .map(|k| format!("{}: {}", quote(k), value(&row[*k])))
                .collect();
            format!("{{{}}}", parts.join(", "))
        })
        .collect();
    format!("[{}]", rows.join(", "))
}

fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "null".into())
}

fn value(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

/// The note before a round of helpers.
pub fn note(n: usize) -> String {
    let (verb, them) = if n == 1 {
        ("is", "it")
    } else {
        ("are", "them")
    };
    format!(
        "{n} of the rows asked for {verb} still missing a value or a source page; looking for {them}."
    )
}

// -- pages loaded ----------------------------------------------------------------------

/// The pages a tool says it loaded: browser_read's `[n] ok · asked → final`
/// lines and a page block's `- URL:` line.
pub fn pages_in(text: &str) -> Vec<String> {
    static OK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\d+\] ok · ").unwrap());
    let mut out = Vec::new();
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        if let Some(url) = line.strip_prefix("- URL: ") {
            out.push(url.trim().to_string());
        } else if let Some(m) = OK.find(line) {
            let rest = line[m.end()..].split(" · ").next().unwrap_or("");
            out.extend(
                rest.split(" → ")
                    .map(str::trim)
                    .filter(|u| u.starts_with("http"))
                    .map(str::to_string),
            );
        }
    }
    out
}

/// The addresses a call itself names (`url`, `urls`): pages it was sent to.
pub fn pages_args(args: &Map<String, Value>) -> Vec<String> {
    let listed: Vec<&Value> = match args.get("urls") {
        Some(Value::Array(urls)) => urls.iter().collect(),
        urls => urls.into_iter().chain(args.get("url")).collect(),
    };
    listed
        .into_iter()
        .filter_map(Value::as_str)
        .filter(|u| u.starts_with("http"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(v: Value) -> Row {
        v.as_object().unwrap().clone()
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn counts_rows_fields_and_loaded_sources() {
        let question = "Find these 3 things: Alpha; Beta (b); Gamma.\n\nEnd with one JSON code block (3 entries; \"not shown\" if missing):\n```json\n{\"rows\": [{\"name\": \"X\", \"value\": \"1\", \"source\": \"https://... (page)\"}]}\n```";
        let spec = spec(question).unwrap();
        assert_eq!(
            spec,
            Spec {
                list: "rows".into(),
                fields: vec!["name".into(), "value".into(), "source".into()],
                key: "name".into(),
                url: Some("source".into()),
                n: Some(3),
                names: Some(vec!["Alpha".into(), "Beta (b)".into(), "Gamma".into()]),
            }
        );

        let reply = "Here.\n```json\n{\"rows\": [{\"name\": \"Alpha\", \"value\": \"7\", \"source\": \"https://a.example/x\"}, {\"name\": \"Beta\", \"value\": \"not shown\", \"source\": \"https://b.example/\"}, {\"name\": \"Delta\", \"value\": \"1\", \"source\": \"https://d.example/\"}]}\n```\nbye";
        let mut loaded: HashSet<String> = [
            canon("https://www.a.example/x/"),
            canon("https://b.example"),
        ]
        .into();
        let mut table = table(&rows(reply, &spec), &spec);
        assert_eq!(
            table.order,
            ["Alpha", "Beta (b)"],
            "Delta was not asked for"
        );
        let count = count(&table, &spec, &loaded);
        assert_eq!(count.missing, ["Beta (b)", "Gamma"]);
        assert_eq!((count.asked, count.done), (9, 3 + 2));

        let prompt = batch_prompt("TASK", &spec, &count.missing, &table, 0);
        assert!(
            prompt.contains("ONLY these 2 entries: Beta (b); Gamma."),
            "{prompt}"
        );
        assert!(prompt.contains("\"value\": \"not shown\""));
        assert!(prompt.contains("{\"rows\": [...]}"));

        // A helper's rows: better ones replace, a row outside its batch or from an unloaded page does not.
        let found = [
            row(json!({"name": "Gamma", "value": "3", "source": "https://g.example/"})),
            row(json!({"name": "Beta", "value": "2", "source": "https://b.example/"})),
            row(json!({"name": "Alpha", "value": "0", "source": "https://never.example/"})),
        ];
        loaded.insert(canon("https://g.example/"));
        let items: HashSet<String> = count.missing.iter().cloned().collect();
        assert_eq!(absorb(&mut table, &found, &spec, &loaded, Some(&items)), 2);
        assert_eq!(table.rows["Alpha"]["value"], "7");
        let after = super::count(&table, &spec, &loaded);
        assert!(after.ratio == 1.0 && after.missing.is_empty(), "{after:?}");

        // The answer keeps its words around the block; the rows come in asked order.
        let merged = render(reply, &spec, &table);
        assert!(
            merged.starts_with("Here.\n```json") && merged.ends_with("```\nbye"),
            "{merged}"
        );
        let names: Vec<Value> = rows(&merged, &spec)
            .iter()
            .map(|r| r["name"].clone())
            .collect();
        assert_eq!(names, [json!("Alpha"), json!("Beta"), json!("Gamma")]);
    }

    #[test]
    fn without_sources_names_or_rows() {
        // A comma list and no source field: filled is enough.
        let packages = spec("Check 2 packages: foo, bar.\n```json\n{\"packages\": [{\"name\": \"foo\", \"version\": \"1.2\"}]}\n```\n(2 entries)").unwrap();
        assert_eq!(packages.names, Some(vec!["foo".into(), "bar".into()]));
        assert_eq!(packages.url, None);

        // Names unknown: N asked, rows short, and a helper may bring new rows.
        let repos = spec("The 5 biggest. One JSON code block (5 entries):\n```json\n{\"repos\": [{\"repo\": \"o/n\", \"stars\": 1}]}\n```").unwrap();
        let mut table = table(
            &[
                row(json!({"repo": "a/b", "stars": 3})),
                row(json!({"repo": "c/d", "stars": "not shown"})),
            ],
            &repos,
        );
        let count = count(&table, &repos, &HashSet::new());
        assert!(repos.names.is_none());
        assert_eq!((count.short, count.asked), (3, 10));
        assert_eq!(count.missing, ["cd"]);
        assert!(
            batch_prompt("T", &repos, &count.missing, &table, 3)
                .contains("Also find up to 3 more entries")
        );
        assert!(batch_prompt("T", &repos, &count.missing, &table, 0).contains("c/d"));
        assert!(
            batch_prompt("T", &repos, &[], &table, 3)
                .contains("other workers do the other entries. Find up to 3 more entries")
        );
        let new = [row(json!({"repo": "e/f", "stars": 9}))];
        assert_eq!(
            absorb(
                &mut table,
                &new,
                &repos,
                &HashSet::new(),
                Some(&set(&["cd"]))
            ),
            1
        );
        assert!(table.rows.contains_key("ef"));

        // Prose questions are left alone.
        assert_eq!(spec("Tell me about X in prose."), None);

        // Fitted to the draft: a value shared by rows is no key; names that are fields, not rows, go.
        let year = spec("For each of the 2 give: its a, its b.\n```json\n{\"r\": [{\"year\": 1, \"name\": \"N\", \"b\": 2}]}\n```\n(2 entries)").unwrap();
        let fitted = fit(
            &year,
            &[
                row(json!({"year": 1, "name": "P", "b": 1})),
                row(json!({"year": 1, "name": "Q", "b": 1})),
            ],
        );
        assert_eq!(fitted.key, "name");
        assert_eq!(fitted.names, None);

        assert!(!filled(&json!("Not shown")));
        assert!(filled(&json!({"a": "not shown", "b": 1})));
        assert!(!filled(&json!([])));
        assert!(!filled(&Value::Null));
    }

    #[test]
    fn reads_the_pages_tools_loaded() {
        let read = "browser_read: 2 pages read in 1.2 s (1 ok, 1 error); tabs closed.\n```\n[1] ok · https://a.example/x → https://a.example/y · A page\ntext\n[2] error · https://b.example — 404\n```";
        assert_eq!(
            pages_in(read),
            ["https://a.example/x", "https://a.example/y"]
        );
        assert_eq!(
            pages_in("### Page\n- URL: https://c.example/\n- Title: C"),
            ["https://c.example/"]
        );
        let args = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(
            pages_args(&args(json!({"urls": ["https://d.example", "not a url"]}))),
            ["https://d.example"]
        );
        assert_eq!(
            pages_args(&args(json!({"url": "https://e.example"}))),
            ["https://e.example"]
        );
        assert_eq!(
            canon("HTTPS://www.Site.example/Path/#top"),
            "site.example/Path"
        );
        assert_eq!(norm(&json!("Café Ünïon")), "cafeunion");
    }
}
