//! Local filtering of the stage queue, shared by the docked panel and the drawer.
//!
//! The filter only chooses which queue rows to show. It never reorders the queue or touches
//! playback, and every row keeps its real queue index, so numbering, jump, remove and the
//! current/next markers stay correct on duplicates.
//!
//! Work happens only when the query or the queue changed. A closed filter and an empty query add
//! nothing per frame, and a steady frame with a query costs a few comparisons.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Global, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, ScrollStrategy, Styled, Window, div, px, rgb,
};
use gpui_component::{
    Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use rytm_core::Track;

use super::{active_palette, queue_panel::rows_of};
use crate::{
    app::UltraFastApp,
    icons::{IconName, icon},
    state::PlaybackCommand,
    views::facts::{song_count, songs_among},
};

/// Keeps the title, artist and album parts of a search key apart. It is a control character, so
/// no folded query term can contain it and a term never matches across two parts.
const PART_BREAK: char = '\u{1f}';
const MAX_TERMS: usize = 8;
const MAX_TERM_CHARS: usize = 96;
/// A request to open the filter is dropped when no queue surface renders within this time.
const OPEN_REQUEST_TTL: Duration = Duration::from_secs(2);
/// Marks the frames in which a queue surface is rendered, so a filter does not outlive its surface.
const SURFACE_KEY: &str = "rytm-queue-filter-surface";

// ---------------------------------------------------------------------------------------------
// Matching keys
// ---------------------------------------------------------------------------------------------

/// Half-width katakana from U+FF66 to U+FF9D, as full-width katakana.
const HALFWIDTH_KATAKANA: [char; 56] = [
    'ヲ', 'ァ', 'ィ', 'ゥ', 'ェ', 'ォ', 'ャ', 'ュ', 'ョ', 'ッ', 'ー', 'ア', 'イ', 'ウ', 'エ', 'オ',
    'カ', 'キ', 'ク', 'ケ', 'コ', 'サ', 'シ', 'ス', 'セ', 'ソ', 'タ', 'チ', 'ツ', 'テ', 'ト', 'ナ',
    'ニ', 'ヌ', 'ネ', 'ノ', 'ハ', 'ヒ', 'フ', 'ヘ', 'ホ', 'マ', 'ミ', 'ム', 'メ', 'モ', 'ヤ', 'ユ',
    'ヨ', 'ラ', 'リ', 'ル', 'レ', 'ロ', 'ワ', 'ン',
];

#[derive(Clone, Copy)]
enum Voicing {
    Dakuten,
    Handakuten,
}

/// Spaces and the middle dots that titles and artists use as spaces.
fn is_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{30fb}' | '\u{00b7}' | '\u{ff65}')
}

fn is_ignorable(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}')
}

fn voiced(c: char, voicing: Voicing) -> Option<char> {
    let u = c as u32;
    let voiced = match (voicing, u) {
        (Voicing::Dakuten, 0x304b..=0x3061) if u % 2 == 1 => u + 1,
        (
            Voicing::Dakuten,
            0x3064 | 0x3066 | 0x3068 | 0x306f | 0x3072 | 0x3075 | 0x3078 | 0x307b,
        ) => u + 1,
        (Voicing::Dakuten, 0x3046) => 0x3094,
        (Voicing::Dakuten, 0x309d) => 0x309e,
        (Voicing::Handakuten, 0x306f | 0x3072 | 0x3075 | 0x3078 | 0x307b) => u + 2,
        _ => return None,
    };
    char::from_u32(voiced)
}

fn unaccent(c: char) -> char {
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// Appends the matching key of `text`: lower case, no spaces, full-width and half-width forms
/// unified, katakana as hiragana, voiced marks composed, accents and curly quotes plain.
fn fold_into(out: &mut String, text: &str) {
    for c in text.chars() {
        if c.is_ascii() {
            if !(c.is_ascii_whitespace() || c.is_ascii_control()) {
                out.push(c.to_ascii_lowercase());
            }
            continue;
        }
        if is_separator(c) || is_ignorable(c) || matches!(c, '\u{0300}'..='\u{036f}') {
            continue;
        }
        let c = match c {
            '\u{ff66}'..='\u{ff9d}' => HALFWIDTH_KATAKANA[c as usize - 0xff66],
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            other => other,
        };
        let c = match c {
            '\u{3099}' | '\u{309b}' | '\u{ff9e}' => {
                compose(out, Voicing::Dakuten);
                continue;
            }
            '\u{309a}' | '\u{309c}' | '\u{ff9f}' => {
                compose(out, Voicing::Handakuten);
                continue;
            }
            '\u{2018}'..='\u{201b}' | '\u{2032}' | '\u{02bc}' => '\'',
            '\u{201c}'..='\u{201f}' | '\u{2033}' => '"',
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{30a1}'..='\u{30f6}' | '\u{30fd}' | '\u{30fe}' => {
                char::from_u32(c as u32 - 0x60).unwrap_or(c)
            }
            other => other,
        };
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
            continue;
        }
        if matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
        {
            out.push(c);
            continue;
        }
        for lower in c
            .to_lowercase()
            .filter(|c| !matches!(c, '\u{0300}'..='\u{036f}'))
        {
            out.push(unaccent(lower));
        }
    }
}

fn compose(out: &mut String, voicing: Voicing) {
    if let Some(composed) = out.chars().next_back().and_then(|c| voiced(c, voicing)) {
        out.pop();
        out.push(composed);
    }
}

pub(crate) fn fold(text: &str) -> String {
    let mut out = String::new();
    fold_into(&mut out, text);
    out
}

/// A query: the folded words that every matching track must contain.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Needle {
    terms: Vec<String>,
}

impl Needle {
    fn parse(raw: &str) -> Self {
        let mut terms: Vec<String> = Vec::new();
        for word in raw.split(is_separator) {
            if terms.len() == MAX_TERMS {
                break;
            }
            let mut term = String::with_capacity(word.len());
            fold_into(&mut term, word);
            if let Some((cut, _)) = term.char_indices().nth(MAX_TERM_CHARS) {
                term.truncate(cut);
            }
            if !term.is_empty() && !terms.contains(&term) {
                terms.push(term);
            }
        }
        Self { terms }
    }

    fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    fn matches(&self, key: &str) -> bool {
        self.terms.iter().all(|term| key.contains(term.as_str()))
    }

    /// Whether every track matching `self` also matches `earlier`, so a search can start from the
    /// hits of `earlier` instead of the whole queue.
    fn narrows(&self, earlier: &Self) -> bool {
        !earlier.is_empty()
            && earlier
                .terms
                .iter()
                .all(|old| self.terms.iter().any(|new| new.contains(old.as_str())))
    }
}

// ---------------------------------------------------------------------------------------------
// Index
// ---------------------------------------------------------------------------------------------

/// Folded search keys of a queue snapshot, one per queue position.
struct QueueIndex {
    keys: String,
    ends: Vec<usize>,
    fingerprint: u64,
}

impl QueueIndex {
    fn build(items: &[Track]) -> Self {
        let mut keys = String::with_capacity(items.len() * 48);
        let mut ends = Vec::with_capacity(items.len());
        for track in items {
            fold_into(&mut keys, &track.title);
            keys.push(PART_BREAK);
            fold_into(&mut keys, &track.artist);
            keys.push(PART_BREAK);
            if let Some(album) = &track.album {
                fold_into(&mut keys, album);
            }
            ends.push(keys.len());
        }
        Self {
            keys,
            ends,
            fingerprint: fingerprint(items),
        }
    }

    fn len(&self) -> usize {
        self.ends.len()
    }

    fn key(&self, position: usize) -> &str {
        let start = position
            .checked_sub(1)
            .map_or(0, |before| self.ends[before]);
        &self.keys[start..self.ends[position]]
    }

    /// Queue positions whose key matches, in queue order, optionally limited to `within`.
    fn search(&self, needle: &Needle, within: Option<&[u32]>) -> Vec<u32> {
        let hit = |position: usize| position < self.len() && needle.matches(self.key(position));
        match within {
            Some(within) => within
                .iter()
                .copied()
                .filter(|&position| hit(position as usize))
                .collect(),
            None => (0..self.len())
                .filter(|&position| hit(position))
                .filter_map(|position| u32::try_from(position).ok())
                .collect(),
        }
    }
}

fn mix(mut hash: u64, bytes: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let step = |hash: u64, word: u64| (hash.rotate_left(5) ^ word).wrapping_mul(K);
    let (chunks, tail) = bytes.as_chunks::<8>();
    for &word in chunks {
        hash = step(hash, u64::from_le_bytes(word));
    }
    for &byte in tail {
        hash = step(hash, u64::from(byte));
    }
    step(hash, bytes.len() as u64)
}

/// Hash of the text a search looks at. It changes when a track is added, removed, moved or
/// renamed, and ignores flags such as liked or cached.
fn fingerprint(items: &[Track]) -> u64 {
    items.iter().fold(items.len() as u64, |hash, track| {
        let hash = mix(hash, track.title.as_bytes());
        let hash = mix(hash, track.artist.as_bytes());
        mix(hash, track.album.as_deref().unwrap_or("").as_bytes())
    })
}

// ---------------------------------------------------------------------------------------------
// Filter state
// ---------------------------------------------------------------------------------------------

/// The snapshot of the queue an index was last checked against.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    revision: u64,
    len: usize,
}

struct Hits {
    needle: Needle,
    needle_gen: u64,
    index_gen: u64,
    rows: Rc<[u32]>,
    selected: usize,
}

#[cfg(test)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Work {
    fingerprints: u32,
    builds: u32,
    full_scans: u32,
    narrowed_scans: u32,
}

/// Index and hits of the current query. Pure, so it is testable without a window.
#[derive(Default)]
struct FilterCore {
    needle: Needle,
    needle_gen: u64,
    index: Option<QueueIndex>,
    index_gen: u64,
    stamp: Option<Stamp>,
    hits: Option<Hits>,
    #[cfg(test)]
    work: Work,
}

impl FilterCore {
    /// Sets the query. Returns whether the folded query changed.
    fn set_query(&mut self, raw: &str) -> bool {
        let needle = Needle::parse(raw);
        if needle == self.needle {
            return false;
        }
        self.needle = needle;
        self.needle_gen += 1;
        if self.needle.is_empty() {
            self.release();
        }
        true
    }

    fn release(&mut self) {
        self.index = None;
        self.stamp = None;
        self.hits = None;
    }

    fn clear(&mut self) {
        self.set_query("");
        self.release();
    }

    fn has_query(&self) -> bool {
        !self.needle.is_empty()
    }

    fn selection(&self) -> Option<usize> {
        let hits = self.hits.as_ref()?;
        if hits.needle_gen != self.needle_gen {
            return None;
        }
        hits.rows.get(hits.selected).map(|&i| i as usize)
    }

    fn step(&mut self, delta: isize) -> Option<usize> {
        let hits = self
            .hits
            .as_mut()
            .filter(|hits| hits.needle_gen == self.needle_gen)?;
        let last = hits.rows.len().checked_sub(1)?;
        hits.selected = hits.selected.saturating_add_signed(delta).min(last);
        Some(hits.selected)
    }

    /// The hits last computed for the current query, if any.
    fn current_hits(&self) -> Option<Rc<[u32]>> {
        self.hits
            .as_ref()
            .filter(|hits| hits.needle_gen == self.needle_gen && self.has_query())
            .map(|hits| Rc::clone(&hits.rows))
    }

    /// Brings the hits up to date with the query and the queue snapshot `items` at `revision`,
    /// and returns them. Without a query it returns `None` and does no work.
    fn sync(&mut self, items: &[Track], revision: u64) -> Option<Rc<[u32]>> {
        if !self.has_query() {
            return None;
        }
        let stamp = Stamp {
            revision,
            len: items.len(),
        };
        let stale = match (&self.index, self.stamp) {
            (Some(_), Some(seen)) if seen == stamp => false,
            (Some(index), Some(_)) => {
                #[cfg(test)]
                {
                    self.work.fingerprints += 1;
                }
                index.len() != items.len() || index.fingerprint != fingerprint(items)
            }
            _ => true,
        };
        self.stamp = Some(stamp);
        if stale {
            #[cfg(test)]
            {
                self.work.builds += 1;
            }
            self.index = Some(QueueIndex::build(items));
            self.index_gen += 1;
        }
        let index = self.index.as_ref()?;
        if let Some(hits) = self
            .hits
            .as_ref()
            .filter(|hits| hits.needle_gen == self.needle_gen && hits.index_gen == self.index_gen)
        {
            return Some(Rc::clone(&hits.rows));
        }
        let earlier = self
            .hits
            .as_ref()
            .filter(|hits| hits.index_gen == self.index_gen && self.needle.narrows(&hits.needle));
        let rows: Rc<[u32]> = match earlier {
            Some(earlier) => {
                #[cfg(test)]
                {
                    self.work.narrowed_scans += 1;
                }
                index.search(&self.needle, Some(&earlier.rows)).into()
            }
            None => {
                #[cfg(test)]
                {
                    self.work.full_scans += 1;
                }
                index.search(&self.needle, None).into()
            }
        };
        self.hits = Some(Hits {
            selected: 0,
            needle: self.needle.clone(),
            needle_gen: self.needle_gen,
            index_gen: self.index_gen,
            rows: Rc::clone(&rows),
        });
        Some(rows)
    }
}

/// Position of queue index `index` among the songs listed: itself for the whole queue, its place
/// among the hits while filtering, `None` when it is filtered out.
pub(super) fn position_of(hits: Option<&[u32]>, index: usize) -> Option<usize> {
    match hits {
        None => Some(index),
        Some(hits) => u32::try_from(index)
            .ok()
            .and_then(|index| hits.binary_search(&index).ok()),
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum ScrollIntent {
    #[default]
    None,
    /// The query changed: show its first hit.
    Top,
    /// The query was emptied: show the current track again.
    Current,
}

/// The one filter of the app. Only one queue surface is visible at a time.
#[derive(Default)]
struct QueueFilter {
    core: FilterCore,
    input: Option<Entity<InputState>>,
    active: bool,
    focus_pending: bool,
    open_request: Option<Instant>,
    scroll: ScrollIntent,
}

impl Global for QueueFilter {}

impl QueueFilter {
    /// Ends the filter. The input keeps its entity but not its text.
    fn reset(&mut self) {
        self.core.clear();
        self.active = false;
        self.focus_pending = false;
        self.scroll = ScrollIntent::None;
    }
}

fn is_composing(cx: &Context<UltraFastApp>) -> bool {
    cx.try_global::<QueueFilter>()
        .and_then(|filter| filter.input.as_ref())
        .is_some_and(|input| input.read(cx).is_composing())
}

pub(super) fn is_active(cx: &Context<UltraFastApp>) -> bool {
    cx.try_global::<QueueFilter>()
        .is_some_and(|filter| filter.active)
}

// ---------------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------------

/// Shows the filter row and focuses its input, for the search button and a shortcut. Returns
/// whether a queue surface is visible now. When none is, the request waits briefly for one
/// that opens in the same action.
pub(crate) fn open(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    cx.default_global::<QueueFilter>().open_request = Some(Instant::now());
    cx.notify();
    super::queue_visible(&app.store, window)
}

/// Ends an active filter and returns key focus to the window, for Escape. Returns whether a
/// filter was active.
pub(crate) fn close(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    let active = is_active(cx);
    if active {
        finish(app, None, window, cx);
    }
    active
}

/// Ends the filter, shows `reveal` (or the current track) in the whole queue and gives key
/// focus back to the window.
pub(super) fn finish(
    app: &mut UltraFastApp,
    reveal: Option<usize>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(filter) = cx.try_global::<QueueFilter>() else {
        return;
    };
    let input = filter.input.clone();
    cx.global_mut::<QueueFilter>().reset();
    if let Some(input) = input {
        input.update(cx, |state, cx| state.set_value("", window, cx));
    }
    let queue = &app.store.playback.queue;
    let target = reveal
        .or(queue.current_index)
        .filter(|&index| index < queue.items.len());
    if let Some(position) = target.and_then(|index| rows_of(app, None).position_of(index)) {
        app.queue_scroll
            .scroll_to_item_strict(position, ScrollStrategy::Center);
    }
    app.window_focus.focus(window, cx);
    cx.notify();
}

/// Drops a filter whose queue went away, without moving key focus.
pub(crate) fn reset(window: &mut Window, cx: &mut Context<UltraFastApp>) {
    let Some(filter) = cx
        .try_global::<QueueFilter>()
        .filter(|filter| filter.active || filter.open_request.is_some())
    else {
        return;
    };
    let input = filter.input.clone();
    cx.global_mut::<QueueFilter>().open_request = None;
    cx.global_mut::<QueueFilter>().reset();
    if let Some(input) = input {
        input.update(cx, |state, cx| state.set_value("", window, cx));
    }
}

/// Scrolls to queue index `index` for the "show current track" button. A filtered-out track
/// ends the filter so it can be shown.
pub(super) fn locate(
    app: &mut UltraFastApp,
    index: usize,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let hits = cx
        .try_global::<QueueFilter>()
        .filter(|filter| filter.active)
        .and_then(|filter| filter.core.current_hits());
    match rows_of(app, hits).position_of(index) {
        Some(position) => {
            app.queue_scroll
                .scroll_to_item_strict(position, ScrollStrategy::Center);
            cx.notify();
        }
        None => finish(app, Some(index), window, cx),
    }
}

fn play_selected(app: &mut UltraFastApp, window: &mut Window, cx: &mut Context<UltraFastApp>) {
    let core = &mut cx.global_mut::<QueueFilter>().core;
    let revision = app.store.playback.queue.revision;
    core.sync(&app.store.playback.queue.items, revision);
    if let Some(index) = core.selection() {
        app.playback(PlaybackCommand::JumpQueue(index, revision), cx);
        finish(app, Some(index), window, cx);
    }
}

fn on_input_event(
    app: &mut UltraFastApp,
    input: &Entity<InputState>,
    event: &InputEvent,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let state = input.read(cx);
    if state.is_composing() {
        return;
    }
    match event {
        InputEvent::Change => {
            let text = state.value();
            let filter = cx.global_mut::<QueueFilter>();
            if filter.core.set_query(&text) {
                filter.scroll = if filter.core.has_query() {
                    ScrollIntent::Top
                } else {
                    ScrollIntent::Current
                };
                cx.notify();
            }
        }
        InputEvent::PressEnter { .. } => play_selected(app, window, cx),
        _ => {}
    }
}

fn on_search_key(
    app: &mut UltraFastApp,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let mods = event.keystroke.modifiers;
    if mods.control
        || mods.alt
        || mods.platform
        || mods.shift
        || event.prefer_character_input
        || is_composing(cx)
    {
        return;
    }
    let step = match event.keystroke.key.as_str() {
        "escape" => {
            if close(app, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        "up" => -1,
        "down" => 1,
        _ => return,
    };
    let core = &mut cx.global_mut::<QueueFilter>().core;
    core.sync(
        &app.store.playback.queue.items,
        app.store.playback.queue.revision,
    );
    if let Some(row) = core.step(step) {
        app.queue_scroll.scroll_to_item(row, ScrollStrategy::Center);
        cx.notify();
        cx.stop_propagation();
    }
}

// ---------------------------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------------------------

/// What one render of the queue drawer needs from the filter.
#[derive(Default)]
pub(super) struct Frame {
    pub(super) selected: Option<usize>,
    /// The search row, shown while the filter is active.
    pub(super) bar: Option<AnyElement>,
    /// Queue indexes to list, in queue order, while a query applies. `None` lists the whole queue.
    pub(super) hits: Option<Rc<[u32]>>,
}

fn input_entity(window: &mut Window, cx: &mut Context<UltraFastApp>) -> Entity<InputState> {
    if let Some(input) = cx
        .try_global::<QueueFilter>()
        .and_then(|filter| filter.input.clone())
    {
        return input;
    }
    let input = cx.new(|cx| InputState::new(window, cx));
    cx.subscribe_in(
        &input,
        window,
        |app, input, event: &InputEvent, window, cx| on_input_event(app, input, event, window, cx),
    )
    .detach();
    cx.default_global::<QueueFilter>().input = Some(input.clone());
    input
}

/// Prepares the filter for one render of the queue drawer of a non-empty queue.
pub(super) fn frame(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Frame {
    let idle = cx
        .try_global::<QueueFilter>()
        .is_none_or(|filter| !filter.active && filter.open_request.is_none());
    if idle {
        return Frame::default();
    }

    let mut reopened = false;
    window.use_keyed_state(SURFACE_KEY, cx, |_, _| reopened = true);
    let input = input_entity(window, cx);
    let filter = cx.global_mut::<QueueFilter>();
    if reopened {
        filter.reset();
        input.update(cx, |state, cx| state.set_value("", window, cx));
    }
    let filter = cx.global_mut::<QueueFilter>();
    let requested = filter
        .open_request
        .take()
        .is_some_and(|at| at.elapsed() < OPEN_REQUEST_TTL);
    if requested {
        filter.active = true;
        filter.focus_pending = true;
        let placeholder = app.store.t("Search this queue", "キュー内を検索");
        input.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx)
        });
    }
    let filter = cx.global_mut::<QueueFilter>();
    if !filter.active {
        return Frame::default();
    }

    let queue = &app.store.playback.queue;
    let hits = filter.core.sync(&queue.items, queue.revision);
    let selected = filter.core.selection();
    match std::mem::take(&mut filter.scroll) {
        ScrollIntent::Top if hits.as_ref().is_some_and(|hits| !hits.is_empty()) => {
            app.queue_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        ScrollIntent::Current => {
            let current = queue.current_index.filter(|&i| i < queue.items.len());
            if let Some(position) = current.and_then(|index| rows_of(app, None).position_of(index))
            {
                app.queue_scroll
                    .scroll_to_item_strict(position, ScrollStrategy::Center);
            }
        }
        _ => {}
    }
    if std::mem::take(&mut filter.focus_pending) {
        let input = input.clone();
        window.defer(cx, move |window, cx| {
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.select_all(window, cx);
            });
        });
    }

    let shown = hits.as_ref().map(|hits| hits.len());
    Frame {
        selected,
        bar: Some(bar(app, &input, queue.items.len(), shown, cx)),
        hits,
    }
}

fn status_text(app: &UltraFastApp, total: usize, shown: Option<usize>) -> String {
    let locale = app.store.locale;
    match shown {
        None => song_count(total, locale),
        Some(0) => app.store.t("No matches", "一致なし").to_owned(),
        Some(shown) => songs_among(shown, total, locale),
    }
}

fn bar(
    app: &UltraFastApp,
    input: &Entity<InputState>,
    total: usize,
    shown: Option<usize>,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let p = active_palette(app);
    let label = app.store.t("Search this queue", "キュー内を検索");
    let close_label = app.store.t("Close search", "検索を閉じる");
    let has_hits = shown.is_some_and(|shown| shown > 0);
    div()
        .id("queue-filter")
        .flex()
        .flex_col()
        .flex_none()
        .gap_1()
        .pb_2()
        .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
            on_search_key(app, event, window, cx);
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(input)
                            .small()
                            .cleanable(true)
                            .prefix(
                                icon(IconName::Search)
                                    .size(px(13.0))
                                    .text_color(rgb(p.muted_text)),
                            )
                            .aria_label(label),
                    ),
                )
                .child(
                    Button::new("queue-filter-close")
                        .ghost()
                        .small()
                        .label(app.store.t("Close", "閉じる"))
                        .tooltip(close_label)
                        .accessibility_label(close_label)
                        .on_click(cx.listener(|app, _, window, cx| {
                            finish(app, None, window, cx);
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_1()
                .text_xs()
                .text_color(rgb(p.muted_text))
                .child(div().flex_none().child(status_text(app, total, shown)))
                .when(has_hits, |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(app.store.t("↑↓  Enter to play", "↑↓ 選択  Enter 再生")),
                    )
                }),
        )
        .into_any_element()
}

/// The list area when the query matches nothing.
pub(super) fn no_match(app: &UltraFastApp) -> AnyElement {
    div()
        .id("queue-no-match")
        .p_3()
        .text_sm()
        .text_color(rgb(active_palette(app).muted_text))
        .child(app.store.t(
            "No tracks match. Esc leaves the search.",
            "一致する曲がありません。Esc で検索を終了します。",
        ))
        .into_any_element()
}

/// The search button of the queue heading. It opens the filter and closes it when pressed again.
pub(super) fn search_button(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> Button {
    let label = crate::app::shortcut_label(
        app.store
            .t("Find in queue (Ctrl+F)", "キュー内を検索（Ctrl+F）"),
    );
    let active = is_active(cx);
    Button::new("queue-search")
        .ghost()
        .xsmall()
        .compact()
        .icon(IconName::Search)
        .selected(active)
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(cx.listener(move |app, _, window, cx| {
            if !close(app, window, cx) {
                open(app, window, cx);
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, album: Option<&str>) -> Track {
        Track {
            id: format!("{title}-{artist}"),
            title: title.to_owned(),
            artist: artist.to_owned(),
            album: album.map(str::to_owned),
            ..Track::default()
        }
    }

    fn queue(rows: &[(&str, &str, Option<&str>)]) -> Vec<Track> {
        rows.iter()
            .map(|&(title, artist, album)| track(title, artist, album))
            .collect()
    }

    fn find(items: &[Track], query: &str) -> Vec<u32> {
        QueueIndex::build(items).search(&Needle::parse(query), None)
    }

    fn hits(core: &mut FilterCore, items: &[Track], revision: u64) -> Vec<u32> {
        core.sync(items, revision)
            .expect("a query applies")
            .to_vec()
    }

    #[test]
    fn fold_unifies_case_width_kana_and_spacing() {
        assert_eq!(fold("Ｙｏａｓｏｂｉ"), "yoasobi");
        assert_eq!(fold("  Taylor　Swift\t"), "taylorswift");
        assert_eq!(fold("ヨルシカ"), "よるしか");
        assert_eq!(fold("ﾖﾙｼｶ"), "よるしか");
        assert_eq!(fold("ＡＢＣ・ＤＥＦ"), "abcdef");
        assert_eq!(fold("Mr.Children"), "mr.children");
        assert_eq!(fold("ミュージック ー"), "みゅーじっくー");
        assert_eq!(fold("ｱｲｳｴｵ ｧｨｩｪｫ ｯ ｰ ﾝ"), "あいうえおぁぃぅぇぉっーん");
    }

    #[test]
    fn fold_composes_voiced_marks_from_every_source() {
        assert_eq!(
            fold("ガギグゲゴザジズゼゾダヂヅデドバビブベボパピプペポヴ"),
            "がぎぐげござじずぜぞだぢづでどばびぶべぼぱぴぷぺぽゔ"
        );
        assert_eq!(fold("が"), fold("か\u{3099}"));
        assert_eq!(fold("ぱ"), fold("は\u{309a}"));
        assert_eq!(fold("ｶﾞ"), "が");
        assert_eq!(fold("ﾊﾟ"), "ぱ");
        assert_eq!(fold("ウ゛"), "ゔ");
        assert_eq!(fold("\u{3099}か"), "か");
        assert_eq!(fold("あ\u{3099}"), "あ");
    }

    #[test]
    fn fold_plains_accents_quotes_and_dashes() {
        assert_eq!(fold("Beyoncé"), "beyonce");
        assert_eq!(fold("Beyonce\u{301}"), "beyonce");
        assert_eq!(fold("ÉCOLE Ñandú"), "ecolenandu");
        assert_eq!(fold("Björk – Ñandú"), "bjork-nandu");
        assert_eq!(fold("Don’t “Stop”"), "don't\"stop\"");
        assert_eq!(fold("a\u{200b}b\u{1f}c"), "abc");
    }

    #[test]
    fn needle_splits_on_every_space_and_drops_repeats() {
        let needle = Needle::parse("  Foo　bar\tFOO ・ ＢＡＺ ");
        assert_eq!(needle.terms, ["foo", "bar", "baz"]);
        assert!(Needle::parse("").is_empty());
        assert!(Needle::parse(" \u{3000}\t・").is_empty());
    }

    #[test]
    fn needle_is_bounded() {
        let many = (0..40)
            .map(|n| format!("w{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(Needle::parse(&many).terms.len(), MAX_TERMS);
        let long = "あ".repeat(500);
        assert_eq!(
            Needle::parse(&long).terms[0].chars().count(),
            MAX_TERM_CHARS
        );
    }

    #[test]
    fn terms_are_anded_across_title_artist_and_album() {
        let items = queue(&[
            ("夜に駆ける", "YOASOBI", Some("THE BOOK")),
            ("群青", "YOASOBI", Some("THE BOOK")),
            ("Lemon", "米津玄師", Some("Bootleg")),
            ("Idol", "YOASOBI", None),
        ]);
        assert_eq!(find(&items, "yoasobi"), [0, 1, 3]);
        assert_eq!(find(&items, "yoasobi book"), [0, 1]);
        assert_eq!(find(&items, "ＹＯＡＳＯＢＩ　群青"), [1]);
        assert_eq!(find(&items, "米津 bootleg lemon"), [2]);
        assert_eq!(find(&items, "yoasobi lemon"), [] as [u32; 0]);
        assert_eq!(find(&items, "the book"), [0, 1]);
    }

    #[test]
    fn japanese_spellings_match_each_other() {
        let items = queue(&[
            ("ありがとう", "ヨルシカ", None),
            ("アリガトウ", "ﾖﾙｼｶ", None),
            ("Thanks", "よるしか", None),
            ("ぱんだ", "宇多田 ヒカル", None),
            ("パンダ", "宇多田ヒカル", None),
        ]);
        assert_eq!(find(&items, "よるしか"), [0, 1, 2]);
        assert_eq!(find(&items, "ヨルシカ ありがとう"), [0, 1]);
        assert_eq!(find(&items, "ぱんだ"), [3, 4]);
        assert_eq!(find(&items, "宇多田ヒカル"), [3, 4]);
        assert_eq!(find(&items, "宇多田 ヒカル"), [3, 4]);
    }

    #[test]
    fn a_term_never_matches_across_two_fields() {
        let items = queue(&[("ab", "cd", Some("ef"))]);
        assert_eq!(find(&items, "ab"), [0]);
        assert_eq!(find(&items, "ab cd ef"), [0]);
        for across in ["bc", "abcd", "de", "cdef"] {
            assert!(find(&items, across).is_empty(), "{across}");
        }
    }

    #[test]
    fn duplicates_keep_their_own_queue_indexes() {
        let items = queue(&[
            ("Same", "A", None),
            ("Other", "B", None),
            ("Same", "A", None),
            ("Same", "A", None),
        ]);
        let hits = find(&items, "same");
        assert_eq!(hits, [0, 2, 3]);
        assert_eq!(position_of(Some(&hits[..]), 2), Some(1));
        assert_eq!(position_of(Some(&hits[..]), 1), None);
    }

    #[test]
    fn positions_cover_the_whole_queue_without_hits() {
        assert_eq!(position_of(None, 9), Some(9));
        assert_eq!(position_of(Some(&[4, 8, 15]), usize::MAX), None);
    }

    #[test]
    fn core_does_no_work_without_a_query() {
        let items = queue(&[("a", "b", None); 3]);
        let mut core = FilterCore::default();
        assert!(core.sync(&items, 1).is_none());
        assert!(!core.set_query("   "));
        assert!(!core.set_query("・　"));
        assert!(core.sync(&items, 2).is_none());
        assert_eq!(core.work, Work::default());
        assert!(core.index.is_none() && core.current_hits().is_none());
    }

    #[test]
    fn core_scans_once_for_one_query_and_snapshot() {
        let items = queue(&[
            ("Alpha", "x", None),
            ("Beta", "y", None),
            ("Alpine", "z", None),
        ]);
        let mut core = FilterCore::default();
        assert!(core.set_query("alp"));
        let first = core.sync(&items, 1).expect("hits");
        assert_eq!(&*first, [0, 2]);
        for _ in 0..50 {
            assert!(Rc::ptr_eq(&first, &core.sync(&items, 1).expect("hits")));
        }
        assert_eq!(
            core.work,
            Work {
                builds: 1,
                full_scans: 1,
                ..Work::default()
            }
        );
        assert!(!core.set_query("ＡＬＰ"));
        assert!(Rc::ptr_eq(&first, &core.sync(&items, 1).expect("hits")));
        assert_eq!(core.work.full_scans, 1);
    }

    #[test]
    fn core_narrows_within_hits_when_the_query_grows() {
        let items = queue(&[
            ("Alpha", "x", None),
            ("Beta", "y", None),
            ("Alpine", "z", None),
            ("Alpaca", "x", None),
        ]);
        let mut core = FilterCore::default();
        core.set_query("al");
        assert_eq!(hits(&mut core, &items, 1), [0, 2, 3]);
        core.set_query("alp x");
        assert_eq!(hits(&mut core, &items, 1), [0, 3]);
        core.set_query("alph x");
        assert_eq!(hits(&mut core, &items, 1), [0]);
        assert_eq!((core.work.full_scans, core.work.narrowed_scans), (1, 2));
        assert_eq!(core.work.builds, 1);
    }

    #[test]
    fn core_scans_everything_again_when_the_query_shrinks_or_changes() {
        let items = queue(&[
            ("Alpha", "x", None),
            ("Beta", "y", None),
            ("Alpine", "z", None),
        ]);
        let mut core = FilterCore::default();
        core.set_query("alph");
        assert_eq!(hits(&mut core, &items, 1), [0]);
        core.set_query("al");
        assert_eq!(hits(&mut core, &items, 1), [0, 2]);
        core.set_query("beta");
        assert_eq!(hits(&mut core, &items, 1), [1]);
        assert_eq!((core.work.full_scans, core.work.narrowed_scans), (3, 0));
    }

    #[test]
    fn narrowed_hits_equal_a_fresh_search() {
        let items = queue(&[
            ("ありがとう", "ヨルシカ", Some("だから僕は音楽を辞めた")),
            ("Thank You", "Yorushika", None),
            ("春泥棒", "ヨルシカ", None),
            ("夜行", "ヨルシカ", Some("負け犬にアンコールはいらない")),
            ("Ｙｏｒｕ", "ｙ", None),
        ]);
        let mut core = FilterCore::default();
        for query in [
            "よ",
            "よる",
            "よるしか",
            "ヨルシカ 春",
            "ヨルシカ 春 泥",
            "yoru",
            "yoru y",
        ] {
            core.set_query(query);
            assert_eq!(hits(&mut core, &items, 1), find(&items, query), "{query}");
        }
        assert!(core.work.narrowed_scans >= 4);
    }

    #[test]
    fn arrow_selection_uses_real_slots_and_resets_on_new_results() {
        let mut items = queue(&[
            ("Skip", "z", None),
            ("Cloud", "a", None),
            ("Skip", "b", None),
            ("Cloud", "a", None),
        ]);
        let mut core = FilterCore::default();
        core.set_query("cloud");
        assert_eq!(hits(&mut core, &items, 1), [1, 3]);
        assert_eq!(core.selection(), Some(1));
        assert_eq!(core.step(-1), Some(0));
        assert_eq!(core.step(1), Some(1));
        assert_eq!(core.step(1), Some(1));
        items[1].is_liked = true;
        core.sync(&items, 2);
        assert_eq!(core.selection(), Some(3));
        items.pop();
        core.sync(&items, 3);
        assert_eq!(core.selection(), Some(1));
        core.set_query("none");
        assert_eq!(core.selection(), None);
        core.sync(&items, 3);
        assert_eq!(core.step(1), None);
        assert_eq!(core.selection(), None);
    }

    #[test]
    fn core_rebuilds_only_when_the_queue_text_changed() {
        let mut items = queue(&[("One", "a", None), ("Two", "b", None), ("Three", "c", None)]);
        let mut core = FilterCore::default();
        core.set_query("t");
        assert_eq!(hits(&mut core, &items, 1), [1, 2]);
        assert_eq!((core.work.builds, core.work.fingerprints), (1, 0));

        items[0].is_liked = true;
        items[1].is_cached = true;
        assert_eq!(hits(&mut core, &items, 2), [1, 2]);
        assert_eq!((core.work.builds, core.work.fingerprints), (1, 1));
        assert_eq!(core.work.full_scans, 1);

        items.swap(0, 1);
        assert_eq!(hits(&mut core, &items, 3), [0, 2]);
        assert_eq!(core.work.builds, 2);

        items.remove(0);
        assert_eq!(hits(&mut core, &items, 4), [1]);
        assert_eq!(core.work.builds, 3);

        items[0].title = "Thirty".to_owned();
        assert_eq!(hits(&mut core, &items, 5), [0, 1]);
        assert_eq!(core.work.builds, 4);

        items.push(track("Ten", "d", None));
        assert_eq!(hits(&mut core, &items, 6), [0, 1, 2]);
        assert_eq!(core.work.builds, 5);
    }

    #[test]
    fn queue_change_restarts_from_the_whole_queue() {
        let mut items = queue(&[("Ab", "x", None), ("Ac", "x", None)]);
        let mut core = FilterCore::default();
        core.set_query("a");
        assert_eq!(hits(&mut core, &items, 1), [0, 1]);
        items.push(track("Abc", "x", None));
        core.set_query("ab");
        assert_eq!(hits(&mut core, &items, 2), [0, 2]);
        assert_eq!((core.work.full_scans, core.work.narrowed_scans), (2, 0));
    }

    #[test]
    fn zero_hits_is_an_empty_list_not_the_whole_queue() {
        let items = queue(&[("a", "b", None)]);
        let mut core = FilterCore::default();
        core.set_query("zzz");
        let none = core.sync(&items, 1).expect("hits");
        assert!(none.is_empty());
        assert_eq!(position_of(Some(&none[..]), 0), None);
    }

    #[test]
    fn emptying_the_query_frees_the_index() {
        let items = queue(&[("a", "b", None)]);
        let mut core = FilterCore::default();
        core.set_query("a");
        core.sync(&items, 1);
        assert!(core.index.is_some());
        assert!(core.set_query(""));
        assert!(core.index.is_none() && core.hits.is_none());
        assert!(core.current_hits().is_none());
        assert!(core.sync(&items, 2).is_none());
        assert_eq!(core.work.builds, 1);
    }

    #[test]
    fn selection_survives_frames_but_not_a_new_query_or_queue() {
        let mut items = queue(&[
            ("Same", "A", None),
            ("Same", "B", None),
            ("Same", "C", None),
        ]);
        let mut core = FilterCore::default();
        core.set_query("same");
        hits(&mut core, &items, 1);
        core.step(1);
        assert_eq!(hits(&mut core, &items, 1), [0, 1, 2]);
        assert_eq!(core.selection(), Some(1));

        items[2].is_liked = true;
        hits(&mut core, &items, 2);
        assert_eq!(core.selection(), Some(1), "flags are not searchable text");

        core.set_query("same b");
        assert_eq!(
            core.selection(),
            None,
            "hits of the old query are not offered"
        );
        assert_eq!(hits(&mut core, &items, 2), [1]);
        assert_eq!(core.selection(), Some(1));

        core.set_query("same");
        hits(&mut core, &items, 2);
        core.step(2);
        items.remove(0);
        hits(&mut core, &items, 3);
        assert_eq!(core.selection(), Some(0));
    }

    #[test]
    fn nothing_is_selectable_without_hits() {
        let items = queue(&[("a", "b", None)]);
        let mut core = FilterCore::default();
        assert_eq!((core.selection(), core.step(1)), (None, None));
        core.set_query("zzz");
        hits(&mut core, &items, 1);
        assert_eq!(
            (core.selection(), core.step(1), core.step(-1)),
            (None, None, None)
        );
        core.set_query("");
        assert_eq!((core.selection(), core.step(1)), (None, None));
    }

    #[test]
    fn fingerprint_follows_searchable_text_only() {
        let mut items = queue(&[("a", "b", Some("c")), ("d", "e", None)]);
        let before = fingerprint(&items);
        items[0].is_liked = true;
        items[0].duration_ms = 10;
        items[0].thumbnail_url = "https://example.invalid/a.jpg".to_owned();
        items[0].id = "another".to_owned();
        assert_eq!(fingerprint(&items), before);
        items[1].album = Some(String::new());
        assert_eq!(fingerprint(&items), before);
        items[1].artist.push('x');
        assert_ne!(fingerprint(&items), before);

        let moved_across_fields = queue(&[("a", "bc", Some("")), ("d", "e", None)]);
        assert_ne!(fingerprint(&moved_across_fields), before);
    }

    #[test]
    fn large_queue_is_searched_correctly() {
        let items: Vec<Track> = (0..60_000)
            .map(|n| {
                track(
                    &format!("Song {n}"),
                    if n % 997 == 0 {
                        "ヨルシカ"
                    } else {
                        "Various"
                    },
                    Some(if n % 5 == 0 { "Five" } else { "Other" }),
                )
            })
            .collect();
        let mut core = FilterCore::default();
        core.set_query("よるしか five");
        let expected: Vec<u32> = (0..60_000).filter(|n| n % 997 == 0 && n % 5 == 0).collect();
        assert_eq!(hits(&mut core, &items, 1), expected);

        core.set_query("よるしか five song 59");
        let narrowed: Vec<u32> = expected
            .into_iter()
            .filter(|n| n.to_string().contains("59"))
            .collect();
        assert_eq!(hits(&mut core, &items, 1), narrowed);
        assert_eq!(core.work.narrowed_scans, 1);
    }

    #[test]
    fn matching_revision_and_len_skips_fingerprint_across_playback_ticks_while_len_change_rebuilds()
    {
        let mut items = queue(&[("Alpha", "a", None), ("Beta", "b", None)]);
        let mut core = FilterCore::default();
        core.set_query("a");
        assert_eq!(hits(&mut core, &items, 7), [0, 1]);
        assert_eq!((core.work.builds, core.work.fingerprints), (1, 0));

        items[0].duration_ms = 180_000;
        items[1].is_liked = true;
        for _ in 0..100 {
            assert_eq!(hits(&mut core, &items, 7), [0, 1]);
        }
        assert_eq!((core.work.builds, core.work.fingerprints), (1, 0));

        items.push(track("Gamma", "c", None));
        assert_eq!(hits(&mut core, &items, 7), [0, 1, 2]);
        assert_eq!((core.work.builds, core.work.fingerprints), (2, 1));
    }

    #[test]
    fn focus_picked_metadata_update_invalidates_queue_filter_stamp() {
        let mut state = rytm_core::state::PlayerEngineState::new(93);
        let original = Track {
            id: "track-1".into(),
            title: "Original Title".into(),
            artist: "Original Artist".into(),
            album: Some("Original Album".into()),
            duration_ms: 120_000,
            ..Track::default()
        };
        state.play_track(original);

        let mut core = FilterCore::default();
        core.set_query("updated");
        assert!(
            hits(
                &mut core,
                &state.snapshot.queue.items,
                state.snapshot.queue.revision
            )
            .is_empty()
        );

        let updated = Track {
            id: "track-1".into(),
            title: "Updated Title".into(),
            artist: "Updated Artist".into(),
            album: Some("Updated Album".into()),
            duration_ms: 120_000,
            ..Track::default()
        };
        assert!(!state.focus_picked(updated));
        assert_eq!(
            hits(
                &mut core,
                &state.snapshot.queue.items,
                state.snapshot.queue.revision
            ),
            [0]
        );
    }
}
