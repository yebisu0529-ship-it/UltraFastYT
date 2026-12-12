use super::{discovery, guide::Guide, sanitize_value};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Matches {
    items: Vec<Value>,
    already_handled: bool,
}

impl Matches {
    pub(super) fn record(&mut self, name: &str, result: &Value) {
        if self.already_handled || result["ok"] == false {
            return;
        }
        if handles_selection(name) || (name == "copilot_action" && result["proposal"].is_object()) {
            self.items.clear();
            self.already_handled = true;
            return;
        }
        if is_search(name) {
            for item in discovery::media(name, result) {
                if self.items.len() >= 96 {
                    break;
                }
                if !self
                    .items
                    .iter()
                    .any(|old| old["id"] == item["id"] && old["axis"] == item["axis"])
                {
                    self.items.push(item);
                }
            }
        }
    }

    pub(super) fn record_codex(&mut self, name: &str, item: &Value) {
        if self.already_handled
            || item["server"] != "ultrafastyt"
            || !(is_search(name) || handles_selection(name) || name == "copilot_action")
        {
            return;
        }
        let result = &item["result"];
        if let Some(data) = result
            .get("structuredContent")
            .or_else(|| result.get("structured_content"))
            .filter(|v| v.is_object())
        {
            self.record(name, data);
        } else if let Some(text) = result["content"][0]["text"].as_str()
            && text.len() <= 128 * 1024
            && let Ok(data) = serde_json::from_str::<Value>(text)
        {
            self.record(name, &data);
        }
    }

    pub(super) fn for_reply(
        mut self,
        reply: &str,
        guide: Option<Guide>,
        auth: Option<&str>,
        token: &str,
    ) -> Option<Value> {
        if let Some(axis) = guide.and_then(|g| g.chart_axis) {
            self.items.retain(|item| item["axis"] == axis);
        }
        if self.items.is_empty() {
            return None;
        }
        let reply = &reply[..reply.floor_char_boundary(32 * 1024)];
        self.items.sort_by_cached_key(|item| {
            if let Some(index) = item["id"].as_str().and_then(|id| reply.find(id)) {
                return (0, index, false);
            }
            let Some(index) = item["title"]
                .as_str()
                .and_then(|title| title_mention(reply, title))
            else {
                return (2, 0, false);
            };
            let start = reply[..index].rfind('\n').map_or(0, |i| i + 1);
            let line = reply[start..].split('\n').next().unwrap_or_default();
            let credited = item["byline"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && line.contains(s));
            (1, index, !credited)
        });
        self.items.truncate(guide.map_or(6, |g| g.max_choices));
        let detail = json!({ "media": self.items });
        Some(sanitize_value(&detail, auth, token))
    }
}

fn title_mention(reply: &str, title: &str) -> Option<usize> {
    if title.chars().nth(2).is_some() {
        return reply.find(title);
    }
    reply.match_indices(title).find_map(|(start, _)| {
        let before = reply[..start].chars().next_back();
        let after = reply[start + title.len()..].chars().next();
        (!before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric))
            .then_some(start)
    })
}

fn is_search(name: &str) -> bool {
    matches!(name, "search_music" | "search_youtube" | "get_charts")
}

fn handles_selection(name: &str) -> bool {
    matches!(
        name,
        "propose_playlist"
            | "create_playlist"
            | "play_music"
            | "play_youtube_video"
            | "enqueue_tracks"
    )
}
