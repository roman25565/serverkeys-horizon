//! The server half: lists every loaded advancement (vanilla's, the data packs' and mods') and
//! sends the tree to a client that asks for it. The client then reads its own progress, which
//! the game already syncs; only what the game shows the player is drawn there (the game sends
//! a client the advancements it may see), so sending the whole list spoils nothing on screen.
//!
//! Wire (`serverkeys:adv_tree`, UTF-8 text, at most [`CHUNK`] bytes a message): the first line of each
//! message is `H\t<generation>\t<part>\t<parts>`, then lines
//! `A\t<id>\t<parent or ->\t<frame t|g|c>\t<icon item id>\t<hidden 0|1>\t<title json>\t<description json>\t<background or ->`.
//! The JSON is a text component as `/tellraw` takes it; serde escapes tabs and line breaks.

use mod_api::serde_json::{Map, Value, json};
use mod_api::*;
use mod_api::text::TextContent;
use std::sync::Mutex;

/// The largest message: well under the game's 1 MiB for a payload.
const CHUNK: usize = 200_000;

#[derive(Default)]
struct Cache {
    /// Bumped by `/reload`: a client with another generation asks again.
    generation: u32,
    /// The tree's messages for `generation`, made at the first request after a load.
    parts: Option<Vec<Vec<u8>>>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache { generation: 1, parts: None });

fn cache<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    f(&mut CACHE.lock().unwrap_or_else(|p| p.into_inner()))
}

/// The data was loaded again (`/reload`): the next request builds a new tree.
pub fn reloaded() {
    cache(|c| {
        c.generation = c.generation.wrapping_add(1).max(1);
        c.parts = None;
    });
}

/// A text component as JSON: literal, translation (with its arguments), key name; style colour
/// and decorations; children as `extra`. Other contents (selectors, scores, NBT) have no reader
/// on a client's screen and become their plain text.
fn text_json(t: &Text) -> Value {
    let mut o = Map::new();
    match &t.content {
        TextContent::Literal(s) => {
            o.insert("text".into(), json!(s));
        }
        TextContent::Translatable { key, fallback, arguments } => {
            o.insert("translate".into(), json!(key));
            if let Some(f) = fallback {
                o.insert("fallback".into(), json!(f));
            }
            if !arguments.is_empty() {
                o.insert("with".into(), Value::Array(arguments.iter().map(text_json).collect()));
            }
        }
        TextContent::Keybind(k) => {
            o.insert("keybind".into(), json!(k));
        }
        _ => {
            o.insert("text".into(), json!(Text::new(t.content.clone()).plain()));
        }
    }
    let s = &t.style;
    if let Some(c) = &s.color {
        o.insert("color".into(), json!(c));
    }
    for (name, v) in [
        ("bold", s.bold),
        ("italic", s.italic),
        ("underlined", s.underlined),
        ("strikethrough", s.strikethrough),
        ("obfuscated", s.obfuscated),
    ] {
        if let Some(v) = v {
            o.insert(name.into(), json!(v));
        }
    }
    if !t.children.is_empty() {
        o.insert("extra".into(), Value::Array(t.children.iter().map(text_json).collect()));
    }
    Value::Object(o)
}

fn background(host: &dyn ServerHost, id: &Identifier) -> Option<String> {
    let file = Identifier::from_parts(id.namespace(), &format!("advancement/{}.json", id.path())).ok()?;
    let v: Value = mod_api::serde_json::from_slice(&host.resource(PackType::ServerData, &file)?).ok()?;
    let b = v.get("display")?.get("background")?.as_str()?;
    (!b.contains(['\t', '\n'])).then(|| b.to_owned())
}

/// One line of the wire for advancement `id`, None when it has no display (recipe unlocks).
fn line(host: &mut dyn ServerHost, id: &Identifier) -> Option<String> {
    let info = host.advancement(id)?;
    let d = info.display.as_ref()?;
    let frame = match d.frame {
        AdvancementFrame::Goal => "g",
        AdvancementFrame::Challenge => "c",
        _ => "t",
    };
    let icon = d.icon.item().id(&*host);
    let parent = info.parent.as_ref().map_or_else(|| "-".to_owned(), |p| p.to_string());
    // The API's display has no background, so a root's comes from its file.
    let background = if info.parent.is_none() { background(host, id) } else { None };
    Some(format!(
        "A\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        info.id,
        parent,
        frame,
        icon,
        if d.hidden { 1 } else { 0 },
        text_json(&d.title),
        text_json(&d.description),
        background.as_deref().unwrap_or("-"),
    ))
}

/// Every advancement with a display, cut into messages.
fn build(host: &mut dyn ServerHost, generation: u32) -> Vec<Vec<u8>> {
    let files = host.list_resources(PackType::ServerData, "advancement", ".json");
    let mut lines = Vec::new();
    for file in files {
        let path = file.path();
        let Some(name) = path.strip_prefix("advancement/").and_then(|p| p.strip_suffix(".json")) else { continue };
        let Ok(id) = Identifier::from_parts(file.namespace(), name) else { continue };
        if let Some(l) = line(host, &id) {
            lines.push(l);
        }
    }
    let mut chunks: Vec<String> = vec![String::new()];
    for l in lines {
        if chunks.last().is_some_and(|c| !c.is_empty() && c.len() + l.len() + 1 > CHUNK) {
            chunks.push(String::new());
        }
        let c = chunks.last_mut().expect("one chunk");
        c.push_str(&l);
        c.push('\n');
    }
    let n = chunks.len();
    eprintln!("[serverkeys] advancement tree: {} messages", n);
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, body)| format!("H\t{generation}\t{i}\t{n}\n{body}").into_bytes())
        .collect()
}

/// A client asked with generation `has` (0: none yet): the tree, unless it has this one.
pub fn answer(host: &mut dyn ServerHost, has: u32) -> Vec<Vec<u8>> {
    let (generation, parts) = cache(|c| (c.generation, c.parts.clone()));
    if has == generation {
        return Vec::new();
    }
    let parts = match parts {
        Some(p) => p,
        None => {
            let p = build(host, generation);
            cache(|c| {
                if c.generation == generation {
                    c.parts = Some(p.clone());
                }
            });
            p
        }
    };
    parts
}
