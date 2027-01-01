use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    future::Future,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext as _, Context, DispatchPhase, Entity, ExternalPaths, FocusHandle, ImageCache,
    ImageCacheError, ImageCacheItem, ImageSource, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, NavigationDirection, ObjectFit, ParentElement, Pixels, Render,
    RenderImage, Resource, Size, StatefulInteractiveElement, Styled, StyledImage, Window,
    WindowBounds, canvas, div, hash, img, prelude::FluentBuilder as _, px, size,
};
use gpui_component::{ActiveTheme as _, WindowExt as _, notification::Notification};
use rytm_core::{AppAxis, PlaybackStatus, SheetSageStatus, WaveformFxMode};
use rytm_server::{BackendResult, RytmBackend};
use serde_json::{Value, json};
use smallvec::{SmallVec, smallvec};

use crate::{
    GpuiDesktopConfig, GpuiSignal, WindowAction,
    components::{
        SHORTCUT_CONTEXT, control_button, dock, sidebar, titlebar,
        track_menu::{self, OpenMenu, new_playlist::NewPlaylist},
    },
    http_client::image_url,
    i18n::Text,
    icons::IconName,
    navigation::{self, Step},
    state::{
        AppStore, LibraryTab, MusicView, PlaybackCommand, SettingsTab, VisualizerMode, YtView,
    },
    theme::{RytmThemePalette, sync_gpui_theme},
    video::{NativeVideoEngine, create_native_video_engine},
    views,
};

pub(crate) const NORMAL_SIZE: Size<Pixels> = size(px(1280.0), px(820.0));
pub(crate) const MINI_SIZE: Size<Pixels> = size(px(360.0), px(112.0));
const ARTWORK_CACHE_MAX_ENTRIES: usize = 384;
const ARTWORK_CACHE_MAX_BYTES: usize = 192 * 1024 * 1024;
const ARTWORK_CACHE_HARD_MAX_ENTRIES: usize = 1024;
const ARTWORK_CACHE_HARD_MAX_BYTES: usize = 512 * 1024 * 1024;
const ARTWORK_CACHE_MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const ARTWORK_REJECTED_MAX: usize = 256;
const ARTWORK_FAILURE_RETRY_TTL: Duration = Duration::from_secs(30);
const ARTWORK_MAX_CONCURRENT_DECODES: usize = 16;
const WALLPAPER_MAX_WIDTH: u32 = 3840;
const WALLPAPER_MAX_HEIGHT: u32 = 2160;
const HIBERNATE_IDLE_DURATION: Duration = Duration::from_secs(30);
const PLACEMENT_SAVE_DEBOUNCE: Duration = Duration::from_millis(600);

fn share_link(
    playback: &rytm_core::PlaybackSnapshot,
    position_ms: u64,
    live_id: Option<&str>,
) -> Option<(String, u64)> {
    let video = playback
        .current_video
        .as_ref()
        .filter(|_| playback.video_mode.is_some() || playback.current_track.is_none());
    let (id, mut link, separator) = if let Some(video) = video {
        (&video.id, format!("https://youtu.be/{}", video.id), '?')
    } else {
        let track = playback.current_track.as_ref()?;
        if track.source == rytm_core::MediaSource::Local {
            return None;
        }
        (
            &track.id,
            format!("https://music.youtube.com/watch?v={}", track.id),
            '&',
        )
    };
    if !rytm_innertube::url_parser::is_video_id(id) {
        return None;
    }
    if video.is_some() && live_id == Some(id.as_str()) {
        return Some((link, 0));
    }
    let seconds = position_ms / 1_000;
    link.push_str(&format!("{separator}t={seconds}s"));
    Some((link, seconds))
}

fn next_window_placement(
    current: &rytm_core::WindowPlacementConfig,
    rect: crate::RectF32,
    maximized: bool,
    mini_mode: bool,
) -> Option<rytm_core::WindowPlacementConfig> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.w.is_finite()
        || !rect.h.is_finite()
        || rect.w < 100.0
        || rect.h < 60.0
    {
        return None;
    }
    let mut next_wp = current.clone();
    if mini_mode {
        next_wp.mini_x = Some(rect.x.round());
        next_wp.mini_y = Some(rect.y.round());
    } else {
        next_wp.x = Some(rect.x.round());
        next_wp.y = Some(rect.y.round());
        next_wp.width = Some(rect.w.round());
        next_wp.height = Some(rect.h.round());
        next_wp.maximized = maximized;
    }
    (next_wp != *current).then_some(next_wp)
}

pub(crate) fn finite_clamped_alpha(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default.clamp(min, max)
    }
}

#[derive(Debug, Default)]
struct LruBudget {
    max_entries: usize,
    max_bytes: usize,
    hard_max_entries: usize,
    hard_max_bytes: usize,
    total_bytes: usize,
    tick: u64,
    last_touch_gen: u64,
    non_monotonic_gen: bool,
    entries: HashMap<u64, (usize, u64, u64)>,
    order: BTreeMap<(u64, u64), ()>,
}

impl LruBudget {
    #[cfg(test)]
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self::new_with_hard(
            max_entries,
            max_bytes,
            max_entries.saturating_mul(3),
            max_bytes.saturating_mul(3),
        )
    }

    fn new_with_hard(
        max_entries: usize,
        max_bytes: usize,
        hard_max_entries: usize,
        hard_max_bytes: usize,
    ) -> Self {
        Self {
            max_entries,
            max_bytes,
            hard_max_entries,
            hard_max_bytes,
            total_bytes: 0,
            tick: 0,
            last_touch_gen: 0,
            non_monotonic_gen: false,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn touch(&mut self, key: u64, paint_gen: u64) {
        if paint_gen < self.last_touch_gen {
            self.non_monotonic_gen = true;
        }
        self.last_touch_gen = paint_gen;
        self.tick = self.tick.wrapping_add(1);
        if self.tick == 0 {
            self.non_monotonic_gen = true;
        }
        let tick = self.tick;
        if let Some((_, last_used, last_gen)) = self.entries.get_mut(&key) {
            self.order.remove(&(*last_used, key));
            *last_used = tick;
            *last_gen = paint_gen;
        } else {
            self.entries.insert(key, (0, tick, paint_gen));
        }
        self.order.insert((tick, key), ());
    }

    fn set_bytes(&mut self, key: u64, bytes: usize) {
        if let Some((old_bytes, _, _)) = self.entries.get_mut(&key) {
            self.total_bytes = self
                .total_bytes
                .saturating_sub(*old_bytes)
                .saturating_add(bytes);
            *old_bytes = bytes;
        }
    }

    fn remove(&mut self, key: u64) {
        if let Some((old_bytes, last_used, _)) = self.entries.remove(&key) {
            self.order.remove(&(last_used, key));
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
        }
    }

    fn clear(&mut self) {
        self.total_bytes = 0;
        self.tick = 0;
        self.last_touch_gen = 0;
        self.non_monotonic_gen = false;
        self.entries.clear();
        self.order.clear();
    }

    fn pop_evictions(&mut self, protect_key: u64, current_paint_gen: u64) -> Vec<u64> {
        let mut evicted = Vec::new();
        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            // Never evict entries painted in the active frame or previous 2 frames
            // below the hard ceiling, eliminating wide-grid thumbnail thrashing.
            let mut stale_victim = None;
            if current_paint_gen > 2 {
                for &(last_used, k) in self.order.keys() {
                    if k == protect_key {
                        continue;
                    }
                    let is_stale = self.entries.get(&k).is_some_and(|&(_, _, gen_id)| {
                        gen_id.saturating_add(2) < current_paint_gen
                    });
                    if is_stale {
                        stale_victim = Some((last_used, k));
                        break;
                    }
                    if !self.non_monotonic_gen {
                        break;
                    }
                }
            }
            let victim = stale_victim.or_else(|| {
                if self.entries.len() > self.hard_max_entries
                    || self.total_bytes > self.hard_max_bytes
                {
                    self.order.keys().copied().find(|&(_, k)| k != protect_key)
                } else {
                    None
                }
            });
            let Some((last_used, victim_key)) = victim else {
                break;
            };
            self.order.remove(&(last_used, victim_key));
            if let Some((bytes, _, _)) = self.entries.remove(&victim_key) {
                self.total_bytes = self.total_bytes.saturating_sub(bytes);
            }
            evicted.push(victim_key);
        }
        evicted
    }
}

fn handle_failed_artwork_key<T>(
    items: &mut HashMap<u64, T>,
    budget: &mut LruBudget,
    failed: &mut FailedArtworkTracker,
    key: u64,
    now: Instant,
) {
    items.remove(&key);
    budget.remove(key);
    failed.record(key, now);
}

fn record_rejected_oversize(
    rejected: &mut (VecDeque<u64>, HashSet<u64>),
    key: u64,
    max_entries: usize,
) {
    if max_entries == 0 || !rejected.1.insert(key) {
        return;
    }
    if rejected.0.len() >= max_entries
        && let Some(evicted) = rejected.0.pop_front()
    {
        rejected.1.remove(&evicted);
    }
    rejected.0.push_back(key);
}

#[derive(Debug)]
struct FailedArtworkTracker {
    ttl: Duration,
    max_entries: usize,
    tick: u64,
    entries: HashMap<u64, (Instant, u64)>,
    order: BTreeMap<(u64, u64), ()>,
}

impl FailedArtworkTracker {
    fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            tick: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn check_fresh(&mut self, key: u64, now: Instant) -> bool {
        let Some(&(recorded, seq)) = self.entries.get(&key) else {
            return false;
        };
        if now.saturating_duration_since(recorded) < self.ttl {
            true
        } else {
            self.entries.remove(&key);
            self.order.remove(&(seq, key));
            false
        }
    }

    fn record(&mut self, key: u64, now: Instant) {
        if self.max_entries == 0 {
            return;
        }
        if let Some(&(_, old_seq)) = self.entries.get(&key) {
            self.order.remove(&(old_seq, key));
        } else if self.entries.len() >= self.max_entries
            && let Some(((_, oldest_key), ())) = self.order.pop_first()
        {
            self.entries.remove(&oldest_key);
        }
        self.tick = self.tick.wrapping_add(1);
        let seq = self.tick;
        self.entries.insert(key, (now, seq));
        self.order.insert((seq, key), ());
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

pub(crate) struct BoundedImageCache {
    items: HashMap<u64, ImageCacheItem>,
    pending_keys: HashSet<u64>,
    budget: LruBudget,
    rejected_oversize: (VecDeque<u64>, HashSet<u64>),
    failed: FailedArtworkTracker,
    paint_gen: u64,
}

impl BoundedImageCache {
    pub(crate) fn new(cx: &mut App) -> Entity<Self> {
        let cache = cx.new(|_| Self {
            items: HashMap::new(),
            pending_keys: HashSet::new(),
            budget: LruBudget::new_with_hard(
                ARTWORK_CACHE_MAX_ENTRIES,
                ARTWORK_CACHE_MAX_BYTES,
                ARTWORK_CACHE_HARD_MAX_ENTRIES,
                ARTWORK_CACHE_HARD_MAX_BYTES,
            ),
            rejected_oversize: (VecDeque::new(), HashSet::new()),
            failed: FailedArtworkTracker::new(ARTWORK_FAILURE_RETRY_TTL, ARTWORK_REJECTED_MAX),
            paint_gen: 0,
        });
        cx.observe_release(&cache, |cache, cx| {
            for (_, item) in cache.items.drain() {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, None);
                }
            }
            cache.pending_keys.clear();
            cache.budget.clear();
            cache.rejected_oversize.0.clear();
            cache.rejected_oversize.1.clear();
            cache.failed.clear();
        })
        .detach();
        cache
    }

    pub(crate) fn begin_frame(&mut self) {
        self.paint_gen = self.paint_gen.saturating_add(1);
    }

    pub(crate) fn peek(&self, resource: &Resource) -> Option<Arc<RenderImage>> {
        let key = hash(resource);
        self.items.get(&key)?.get()?.ok()
    }

    pub(crate) fn drop_non_active(
        &mut self,
        keep_keys: &[u64],
        mut window: Option<&mut Window>,
        cx: &mut App,
    ) -> usize {
        let drop_keys: Vec<u64> = self
            .items
            .keys()
            .copied()
            .filter(|key| !keep_keys.contains(key))
            .collect();
        let mut dropped = 0;
        for key in drop_keys {
            if let Some(item) = self.items.remove(&key) {
                self.pending_keys.remove(&key);
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, window.as_deref_mut());
                }
                self.budget.remove(key);
                dropped += 1;
            }
        }
        dropped
    }
}

impl ImageCache for BoundedImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        if self.rejected_oversize.1.contains(&key) {
            return Some(Err(ImageCacheError::Other(Arc::new(anyhow::anyhow!(
                "artwork exceeds {} MiB decoded budget",
                ARTWORK_CACHE_MAX_ENTRY_BYTES / (1024 * 1024)
            )))));
        }
        let now = Instant::now();
        if self.failed.check_fresh(key, now) {
            return Some(Err(ImageCacheError::Other(Arc::new(anyhow::anyhow!(
                "artwork fetch failed recently; retrying after cooldown"
            )))));
        }
        if !self.items.contains_key(&key)
            && self.pending_keys.len() >= ARTWORK_MAX_CONCURRENT_DECODES
        {
            self.pending_keys
                .retain(|k| self.items.get(k).is_some_and(|item| item.get().is_none()));
            if self.pending_keys.len() >= ARTWORK_MAX_CONCURRENT_DECODES {
                return None;
            }
        }
        self.budget.touch(key, self.paint_gen);
        let result = self
            .items
            .entry(key)
            .or_insert_with(|| ImageCacheItem::new(resource, cx))
            .use_image(window);
        match &result {
            None => {
                self.pending_keys.insert(key);
            }
            Some(Ok(image)) => {
                self.pending_keys.remove(&key);
                let entry_bytes = render_image_bytes(image);
                if entry_bytes > ARTWORK_CACHE_MAX_ENTRY_BYTES {
                    self.items.remove(&key);
                    self.budget.remove(key);
                    record_rejected_oversize(
                        &mut self.rejected_oversize,
                        key,
                        ARTWORK_REJECTED_MAX,
                    );
                    cx.drop_image(Arc::clone(image), Some(window));
                    return Some(Err(ImageCacheError::Other(Arc::new(anyhow::anyhow!(
                        "artwork exceeds {} MiB decoded budget",
                        ARTWORK_CACHE_MAX_ENTRY_BYTES / (1024 * 1024)
                    )))));
                }
                self.budget.set_bytes(key, entry_bytes);
            }
            Some(Err(_)) => {
                self.pending_keys.remove(&key);
                handle_failed_artwork_key(
                    &mut self.items,
                    &mut self.budget,
                    &mut self.failed,
                    key,
                    now,
                );
            }
        }
        for evicted_key in self.budget.pop_evictions(key, self.paint_gen) {
            self.pending_keys.remove(&evicted_key);
            if let Some(item) = self.items.remove(&evicted_key)
                && let Some(Ok(old_image)) = item.get()
            {
                cx.drop_image(old_image, Some(window));
            }
        }
        result
    }
}

fn render_image_bytes(image: &RenderImage) -> usize {
    (0..image.frame_count())
        .map(|index| image.as_bytes(index).map_or(0, <[u8]>::len))
        .sum()
}

fn decode_wallpaper_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut rgba = crate::image_hq::decode_bounded_rgba(
        bytes,
        crate::image_hq::DEFAULT_MAX_IMAGE_DIM,
        crate::image_hq::DEFAULT_MAX_IMAGE_DIM,
        crate::image_hq::DEFAULT_MAX_DECODED_BYTES,
    )
    .ok()?;
    let (src_w, src_h) = rgba.dimensions();
    if src_w > WALLPAPER_MAX_WIDTH || src_h > WALLPAPER_MAX_HEIGHT {
        let scale = (f64::from(WALLPAPER_MAX_WIDTH) / f64::from(src_w))
            .min(f64::from(WALLPAPER_MAX_HEIGHT) / f64::from(src_h));
        let dst_w = ((f64::from(src_w) * scale).round() as u32).max(1);
        let dst_h = ((f64::from(src_h) * scale).round() as u32).max(1);
        rgba =
            crate::image_hq::resize_rgba(&rgba, dst_w, dst_h, crate::image_hq::HqFilter::Lanczos3)
                .ok()?;
        crate::image_hq::sharpen_luma_cas_inplace(&mut rgba, 0.18, 6);
    }
    Some(crate::image_hq::rgba_to_render_image(rgba))
}

pub struct UltraFastApp {
    pub store: AppStore,
    pub video_engine: Box<dyn NativeVideoEngine>,
    pub(crate) cinema: Entity<views::cinema::CinemaState>,
    pub window_focus: FocusHandle,
    pub(crate) visible: bool,
    pub(crate) tray_available: bool,
    pub(crate) stop_playback: std::sync::Arc<dyn Fn() + Send + Sync>,
    pub(crate) tasks: Vec<gpui::Task<()>>,
    normal_size: Size<Pixels>,
    applied_palette: RytmThemePalette,
    refresh_search_labels: bool,
    artwork_cache: Entity<BoundedImageCache>,
    pub(crate) queue_scroll: gpui::UniformListScrollHandle,
    pub(crate) queue_scroll_target: Option<usize>,
    pub(crate) track_menu: Option<OpenMenu>,
    pub(crate) new_playlist: Option<NewPlaylist>,
    wallpaper: Option<Arc<RenderImage>>,
    pub(crate) glass: crate::glass::Backdrop,
    wallpaper_task: Option<gpui::Task<()>>,
    placement_save_task: Option<gpui::Task<()>>,
    last_dwm_dark: Option<bool>,
    last_pushed_toast_seq: u64,
    hidden_since: Option<Instant>,
    hibernated: bool,
    lyrics_offset_seq: u64,
    waveform_fetch_seq: u64,
    waveform_fetch_track_id: Option<String>,
    waveform_fx_seq: u64,
    ui_snapshot_seq: u64,
    last_ui_controls: Option<(u64, Vec<Control>)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ControlAction {
    Playback(PlaybackCommand),
    Music(MusicView),
    YouTube(YtView),
    LibraryTab(LibraryTab),
    SettingsTab(SettingsTab),
    Visualizer(VisualizerMode),
    Toggle(Overlay),
    ToggleTalkTranslate,
    CloseOverlay,
    Auth(bool),
    Window(WindowAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Copilot,
    Palette,
    Settings,
    Shortcuts,
    Queue,
    HardwareSetup,
    NewPlaylist,
}

impl Overlay {
    /// At the side of the window, where it can stay open. The others are dialogs.
    fn is_drawer(self) -> bool {
        matches!(self, Self::Copilot | Self::Queue)
    }
}

#[derive(Clone, Copy)]
pub struct Control {
    pub id: &'static str,
    pub label: Text,
    pub icon: IconName,
    pub action: ControlAction,
}

impl Control {
    pub const fn new(id: &'static str, label: Text, icon: IconName, action: ControlAction) -> Self {
        Self {
            id,
            label,
            icon,
            action,
        }
    }
}

pub const MINI_CONTROL: Control = Control::new(
    "mini",
    Text::MiniPlayer,
    IconName::Minimize2,
    ControlAction::Window(WindowAction::ToggleMini),
);
const CLOSE_OVERLAY: Control = Control::new(
    "close-overlay",
    Text::Close,
    IconName::X,
    ControlAction::CloseOverlay,
);

pub struct Shortcut {
    pub keys: &'static str,
    pub label: Text,
    key: &'static str,
    modifier: Modifier,
    action: ControlAction,
}

impl Shortcut {
    const fn new(
        keys: &'static str,
        label: Text,
        key: &'static str,
        modifier: Modifier,
        action: ControlAction,
    ) -> Self {
        Self {
            keys,
            label,
            key,
            modifier,
            action,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Modifier {
    None,
    Shift,
    Control,
}

pub(crate) fn shortcut_label(keys: &'static str) -> gpui::SharedString {
    if cfg!(target_os = "macos") && keys.contains("Ctrl+") {
        keys.replace("Ctrl+", "Cmd+").into()
    } else {
        keys.into()
    }
}

fn primary_modifier(mods: gpui::Modifiers, macos: bool) -> bool {
    !mods.alt
        && !mods.function
        && ((mods.control && !mods.platform) || (macos && mods.platform && !mods.control))
}

/// Where the keyboard focus is, as far as plain-key shortcuts care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyFocus {
    /// A text field has the keyboard.
    pub text_input: bool,
    /// The window itself has the focus and no control in it.
    pub window: bool,
    /// One of the app's own controls has it. They leave plain keys to the shortcuts.
    pub own_control: bool,
}

impl KeyFocus {
    /// Whether a plain key is a shortcut. Any other control keeps its keys: a button reached
    /// with Tab takes Space and Enter for itself.
    pub(crate) fn takes_shortcuts(self) -> bool {
        !self.text_input && (self.window || self.own_control)
    }
}

/// The width a drawer takes beside the page. The page keeps at least that of a narrow window.
fn side_pane_width(overlay: Overlay, window_width: f32) -> Option<f32> {
    let pane = match overlay {
        Overlay::Copilot => 400.0,
        Overlay::Queue => 352.0,
        _ => return None,
    };
    (window_width >= 1280.0).then_some(pane)
}

/// Alt with an arrow walks the pages, as in a browser. On macOS, Option with an arrow moves by
/// words in a text field, and Cmd+[ and Cmd+] walk the pages too.
fn page_step(key: &str, mods: gpui::Modifiers, typing: bool, macos: bool) -> Option<Step> {
    if mods.control || mods.shift || mods.function || mods.alt == mods.platform {
        return None;
    }
    match key {
        "left" if mods.alt && !(macos && typing) => Some(Step::Back),
        "right" if mods.alt && !(macos && typing) => Some(Step::Forward),
        "[" if macos && mods.platform => Some(Step::Back),
        "]" if macos && mods.platform => Some(Step::Forward),
        _ => None,
    }
}

fn command_toggle(key: &str, shift: bool, cinema: bool, held: bool) -> Option<ControlAction> {
    if held {
        return None;
    }
    if !shift && key.eq_ignore_ascii_case("k") {
        Some(ControlAction::Toggle(Overlay::Palette))
    } else if !shift && key.eq_ignore_ascii_case("j") {
        Some(ControlAction::Toggle(Overlay::Copilot))
    } else if shift && cinema && key.eq_ignore_ascii_case("l") {
        Some(ControlAction::ToggleTalkTranslate)
    } else {
        None
    }
}

pub static SHORTCUTS: &[Shortcut] = &[
    Shortcut::new(
        "M",
        Text::Mute,
        "m",
        Modifier::None,
        ControlAction::Playback(PlaybackCommand::ToggleMute),
    ),
    Shortcut::new(
        "Shift+M",
        Text::Music,
        "m",
        Modifier::Shift,
        ControlAction::Music(MusicView::Home),
    ),
    Shortcut::new(
        "V",
        Text::Cinema,
        "v",
        Modifier::None,
        ControlAction::YouTube(YtView::Cinema),
    ),
    Shortcut::new(
        "Space",
        Text::Play,
        "space",
        Modifier::None,
        ControlAction::Playback(PlaybackCommand::Toggle),
    ),
    Shortcut::new(
        "Shift+P",
        Text::Previous,
        "p",
        Modifier::Shift,
        ControlAction::Playback(PlaybackCommand::Previous),
    ),
    Shortcut::new(
        "Shift+N",
        Text::Next,
        "n",
        Modifier::Shift,
        ControlAction::Playback(PlaybackCommand::Next),
    ),
    Shortcut::new(
        "←",
        Text::SeekBackward,
        "left",
        Modifier::None,
        ControlAction::Playback(PlaybackCommand::SeekBy(-5000)),
    ),
    Shortcut::new(
        "→",
        Text::SeekForward,
        "right",
        Modifier::None,
        ControlAction::Playback(PlaybackCommand::SeekBy(5000)),
    ),
    Shortcut::new(
        "↑",
        Text::VolumeUp,
        "up",
        Modifier::None,
        ControlAction::Playback(PlaybackCommand::VolumeBy(0.05)),
    ),
    Shortcut::new(
        "↓",
        Text::VolumeDown,
        "down",
        Modifier::None,
        ControlAction::Playback(PlaybackCommand::VolumeBy(-0.05)),
    ),
    Shortcut::new(
        "L",
        Text::Stage,
        "l",
        Modifier::None,
        ControlAction::Music(MusicView::Stage),
    ),
    Shortcut::new(
        "E",
        Text::Eq,
        "e",
        Modifier::None,
        ControlAction::Music(MusicView::Eq),
    ),
    Shortcut::new(
        "Q",
        Text::Queue,
        "q",
        Modifier::None,
        ControlAction::Toggle(Overlay::Queue),
    ),
    Shortcut::new(
        "F",
        Text::Fullscreen,
        "f",
        Modifier::None,
        ControlAction::Window(WindowAction::ToggleFullscreen),
    ),
    Shortcut::new(
        "Ctrl+K",
        Text::CommandPalette,
        "k",
        Modifier::Control,
        ControlAction::Toggle(Overlay::Palette),
    ),
    Shortcut::new(
        "Ctrl+J",
        Text::Copilot,
        "j",
        Modifier::Control,
        ControlAction::Toggle(Overlay::Copilot),
    ),
    Shortcut::new(
        "?",
        Text::Shortcuts,
        "?",
        Modifier::None,
        ControlAction::Toggle(Overlay::Shortcuts),
    ),
    Shortcut::new(
        "Escape",
        Text::Close,
        "escape",
        Modifier::None,
        ControlAction::CloseOverlay,
    ),
];

impl UltraFastApp {
    pub(crate) fn invalidate_ui_snapshot(&mut self) {
        self.last_ui_controls = None;
    }

    pub(crate) fn new(
        cfg: &GpuiDesktopConfig,
        tray_available: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut store = AppStore::new(cfg);
        let video_engine = create_native_video_engine();
        store.video_engine_label = video_engine.label().into();
        let applied_palette = RytmThemePalette::resolve(&store.config, None);
        sync_gpui_theme(&applied_palette, cx);
        let window_focus = cx.focus_handle();
        window_focus.focus(window, cx);
        let artwork_cache = BoundedImageCache::new(cx);
        let cinema = cx.new(|_| views::cinema::CinemaState::default());
        cx.observe(&cinema, |_, _, cx| cx.notify()).detach();
        let mut app = Self {
            store,
            video_engine,
            cinema,
            window_focus,
            visible: true,
            tray_available,
            stop_playback: cfg.stop_playback.clone(),
            tasks: Vec::new(),
            normal_size: initial_normal_size(&cfg.initial_config),
            applied_palette,
            refresh_search_labels: false,
            artwork_cache,
            queue_scroll: gpui::UniformListScrollHandle::new(),
            queue_scroll_target: None,
            track_menu: None,
            new_playlist: None,
            wallpaper: None,
            glass: crate::glass::Backdrop::default(),
            wallpaper_task: None,
            placement_save_task: None,
            last_dwm_dark: None,
            last_pushed_toast_seq: 0,
            hidden_since: None,
            hibernated: false,
            lyrics_offset_seq: 0,
            waveform_fetch_seq: 0,
            waveform_fetch_track_id: None,
            waveform_fx_seq: 0,
            ui_snapshot_seq: 0,
            last_ui_controls: None,
        };
        app.sync_dwm_backdrop(window);
        cx.observe_window_bounds(window, |app, window, cx| {
            if !app.visible || is_window_minimized(window) {
                app.note_hidden_or_minimized();
                app.video_engine.stop(Some(window));
            } else {
                let was_hidden = app.hidden_since.is_some();
                app.clear_hibernate_idle();
                app.record_window_placement(window, cx);
                let fullscreen_changed = app.store.fullscreen != window.is_fullscreen();
                if fullscreen_changed {
                    app.store.fullscreen = window.is_fullscreen();
                    app.last_ui_controls = None;
                }
                if was_hidden || fullscreen_changed {
                    cx.notify();
                }
            }
        })
        .detach();
        cx.observe_window_visibility(window, |app, visibility, window, cx| {
            if !app.visible || !visibility.is_visible() || is_window_minimized(window) {
                app.note_hidden_or_minimized();
                app.video_engine.stop(Some(window));
            } else {
                let was_hidden = app.hidden_since.is_some();
                app.clear_hibernate_idle();
                if was_hidden
                    || (app.store.axis == AppAxis::YouTube && app.store.yt_view == YtView::Cinema)
                {
                    cx.notify();
                }
            }
        })
        .detach();
        cx.on_release(|app, cx| {
            app.glass.clear(cx);
            if let Some(old) = app.wallpaper.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();
        app.refresh_wallpaper(cx);
        app.start_visual_ticker(cx);
        app
    }

    pub(crate) fn watching_video(&self) -> bool {
        self.store.axis == AppAxis::YouTube
            && self.store.yt_view == YtView::Cinema
            && self.store.playback.current_video.is_some()
    }

    pub(crate) fn show_sidebar(&self) -> bool {
        !(self.store.fullscreen
            || self.store.focus_mode
            || (self.watching_video() && self.store.cinema_theater))
    }

    pub(crate) fn content_width(&self, window: &Window) -> f32 {
        let width = f32::from(window.viewport_size().width);
        if self.show_sidebar() {
            width - sidebar::width_for(width) - self.side_pane(window).unwrap_or(0.0)
        } else {
            width
        }
    }

    /// What the Copilot or the queue takes of the window while it stands beside the page.
    /// Without enough room it lies over the page, as it does over a video.
    pub(crate) fn side_pane(&self, window: &Window) -> Option<f32> {
        if self.store.mini_mode || self.watching_video() || !self.show_sidebar() {
            return None;
        }
        side_pane_width(self.open_drawer()?, f32::from(window.viewport_size().width))
    }

    pub(crate) fn is_effectively_visible(&self) -> bool {
        self.visible && self.hidden_since.is_none()
    }

    fn visual_ticker_state(&self, reduce_motion: bool) -> VisualTickerState {
        let visible = self.is_effectively_visible();
        let effective_fx = self.store.effective_waveform_fx(reduce_motion);
        let playing = self.store.playback.status == PlaybackStatus::Playing;
        let music_axis = self.store.axis == AppAxis::Music;
        let mini_mode = self.store.mini_mode;
        let music_visual_surface = music_axis
            && !mini_mode
            && matches!(self.store.music_view, MusicView::Stage | MusicView::Eq);
        let cinema_active = self.watching_video()
            && !self.store.cinema_audio_only
            && !mini_mode
            && self.video_engine.is_loaded()
            && !self.video_engine.viewport_hidden()
            && self.video_engine.status().is_none();
        let visualizer_active = self.store.visualizer_mode != VisualizerMode::Off
            || self.store.music_view == MusicView::Eq;
        let loading_anim = !reduce_motion && self.store.loading_indicator_visible();
        let cover_flow_anim = self.store.cover_flow_animating
            && music_axis
            && self.store.music_view == MusicView::Stage
            && !mini_mode;
        VisualTickerState {
            visible,
            playing,
            cinema_active,
            music_axis,
            music_visual_surface,
            mini_mode,
            effective_fx,
            visualizer_active,
            reduce_motion,
            loading_anim,
            cover_flow_anim,
        }
    }

    fn start_visual_ticker(&mut self, cx: &mut Context<Self>) {
        self.tasks.push(cx.spawn(async move |view, cx| {
            let mut last_tick = std::time::Instant::now();
            loop {
                let delay_ms = cx
                    .update(|cx| {
                        view.read_with(cx, |app, cx| {
                            let ticker = app.visual_ticker_state(cx.reduce_motion());
                            visual_ticker_delay_ms(ticker)
                        })
                    })
                    .unwrap_or(350_u64);

                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;
                let dt = last_tick.elapsed().as_secs_f32().clamp(0.0, 0.25);
                last_tick = std::time::Instant::now();

                let keep_going = cx
                    .update(|cx| {
                        view.update(cx, |app, cx| {
                            crate::video::drain_retired_surfaces();
                            let ticker = app.visual_ticker_state(cx.reduce_motion());

                            if ticker.visible && ticker.music_axis && ticker.playing {
                                if crate::glass::glass_mode(app).is_some() {
                                    app.glass.advance(dt, ticker.effective_fx);
                                }
                                app.store.step_spectrum_smoothing(dt);
                                app.store.step_waveform_frame(dt, ticker.reduce_motion);
                            } else if !ticker.playing
                                && (app.store.waveform_frame.beat_pulse > 0.0
                                    || app.store.waveform_frame.drop_impact > 0.0)
                            {
                                app.store.clear_waveform_transients();
                            }

                            if should_visual_ticker_notify(ticker) {
                                if !ticker.reduce_motion {
                                    app.store.step_anim_phase(dt);
                                }
                                cx.notify();
                            }
                        })
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        }));
    }

    pub fn sidebar_controls(&self) -> SmallVec<[Control; 12]> {
        use ControlAction as Action;

        let mut controls = smallvec![Control::new(
            "music",
            Text::Music,
            IconName::Music,
            Action::Music(MusicView::Home)
        )];
        if self.store.config.youtube_axis_enabled {
            controls.push(Control::new(
                "youtube",
                Text::YouTube,
                IconName::Monitor,
                Action::YouTube(YtView::Home),
            ));
        }
        match self.store.axis {
            AppAxis::Music => controls.extend([
                Control::new(
                    "home",
                    Text::Home,
                    IconName::House,
                    Action::Music(MusicView::Home),
                ),
                Control::new(
                    "explore",
                    Text::Explore,
                    IconName::Compass,
                    Action::Music(MusicView::Explore),
                ),
                Control::new(
                    "discover",
                    Text::Discover,
                    IconName::DiscAlbum,
                    Action::Music(MusicView::Discover),
                ),
                Control::new(
                    "library",
                    Text::Library,
                    IconName::Library,
                    Action::Music(MusicView::Library),
                ),
                Control::new(
                    "stage",
                    Text::Stage,
                    IconName::Mic,
                    Action::Music(MusicView::Stage),
                ),
                Control::new(
                    "eq",
                    Text::Eq,
                    IconName::SlidersHorizontal,
                    Action::Music(MusicView::Eq),
                ),
            ]),
            AppAxis::YouTube => controls.extend([
                Control::new(
                    "home",
                    Text::Home,
                    IconName::House,
                    Action::YouTube(YtView::Home),
                ),
                Control::new(
                    "cinema",
                    Text::Cinema,
                    IconName::Clapperboard,
                    Action::YouTube(YtView::Cinema),
                ),
                Control::new(
                    "subscriptions",
                    Text::Subscriptions,
                    IconName::Layers,
                    Action::YouTube(YtView::Subscriptions),
                ),
                Control::new(
                    "watch-later",
                    Text::WatchLater,
                    IconName::Clock,
                    Action::YouTube(YtView::WatchLater),
                ),
            ]),
        }
        controls.extend([
            Control::new(
                "copilot",
                Text::Copilot,
                IconName::Bot,
                Action::Toggle(Overlay::Copilot),
            ),
            Control::new(
                "palette",
                Text::CommandPalette,
                IconName::Search,
                Action::Toggle(Overlay::Palette),
            ),
            Control::new(
                "settings",
                Text::Settings,
                IconName::Settings,
                Action::Toggle(Overlay::Settings),
            ),
            MINI_CONTROL,
        ]);
        controls
    }

    pub fn dock_controls(&self) -> [Control; 4] {
        let (label, icon) = if matches!(
            self.store.playback.status,
            PlaybackStatus::Playing | PlaybackStatus::Loading
        ) {
            (Text::Pause, IconName::Pause)
        } else {
            (Text::Play, IconName::Play)
        };
        [
            Control::new(
                "prev",
                Text::Previous,
                IconName::SkipBack,
                ControlAction::Playback(PlaybackCommand::Previous),
            ),
            Control::new(
                "play-pause",
                label,
                icon,
                ControlAction::Playback(PlaybackCommand::Toggle),
            ),
            Control::new(
                "next",
                Text::Next,
                IconName::SkipForward,
                ControlAction::Playback(PlaybackCommand::Next),
            ),
            Control::new(
                "queue",
                Text::Queue,
                IconName::ListMusic,
                ControlAction::Toggle(Overlay::Queue),
            ),
        ]
    }

    pub fn auth_control(&self) -> Control {
        let signed_in = self.store.account.signed_in;
        let label = if signed_in {
            Text::SwitchAccount
        } else {
            Text::SignIn
        };
        Control::new(
            "auth",
            label,
            IconName::CircleUser,
            ControlAction::Auth(signed_in),
        )
    }

    pub(crate) fn copy_playback_link(&mut self, cx: &mut Context<Self>) {
        let store = &mut self.store;
        let live_id = store
            .yt_watch
            .as_ref()
            .filter(|d| d.is_live)
            .map(|d| d.video.id.as_str());
        let message = match share_link(&store.playback, store.playback_position_ms(), live_id) {
            Some((link, seconds)) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                if seconds == 0 {
                    store.t("Link copied", "リンクをコピーしました").to_owned()
                } else {
                    let at = views::palette::format_mmss(seconds * 1_000);
                    if store.locale == crate::i18n::Locale::Ja {
                        format!("{at} からのリンクをコピーしました")
                    } else {
                        format!("Copied link starting at {at}")
                    }
                }
            }
            None => store
                .t(
                    "Play a YouTube song or video to copy its link",
                    "配信曲や動画の再生中にリンクをコピーできます",
                )
                .to_owned(),
        };
        store.toast("info", message);
        cx.notify();
    }

    pub(crate) fn open_current_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.config.youtube_axis_enabled {
            return;
        }
        let playback = &self.store.playback;
        if playback.video_mode.is_none()
            && let Some(track) = &playback.current_track
            && track.source != rytm_core::MediaSource::Local
        {
            let id = track.id.clone();
            self.run_backend(
                move |backend| async move { backend.handoff(AppAxis::YouTube, Some(id), None).await },
                |app, snapshot, _| {
                    app.store.set_playback(snapshot);
                    if app.store.axis == AppAxis::YouTube {
                        app.store.yt_view = YtView::Cinema;
                    }
                },
                cx,
            );
        } else {
            self.dispatch(ControlAction::YouTube(YtView::Cinema), window, cx);
        }
    }

    fn select_axis(&mut self, axis: AppAxis, cx: &mut Context<Self>) {
        if self.store.axis == axis {
            return;
        }
        self.store.begin_axis_move(axis);
        self.run_backend_with_err(
            move |backend| async move { PlaybackCommand::Axis(axis).execute(&*backend).await },
            |app, snapshot, _| app.store.finish_axis_move(Some(snapshot.axis_revision)),
            |app, _| app.store.finish_axis_move(None),
            cx,
        );
    }

    pub fn dispatch(&mut self, action: ControlAction, window: &mut Window, cx: &mut Context<Self>) {
        // `window_action` records the dismissal itself when the mini player closes the setup.
        let in_first_run_setup = !matches!(action, ControlAction::Window(_))
            && self.overlay() == Some(Overlay::HardwareSetup)
            && !self.store.config.hardware_setup_completed;
        match action {
            ControlAction::Playback(command) => self.playback(command, cx),
            ControlAction::Music(view) => {
                self.store.close_popovers();
                self.video_engine.stop(Some(window));
                if view != MusicView::Stage {
                    self.store.cover_flow_animating = false;
                }
                if self.store.music_view != view || self.store.axis != AppAxis::Music {
                    self.last_ui_controls = None;
                }
                self.store.music_view = view;
                self.select_axis(AppAxis::Music, cx);
            }
            ControlAction::YouTube(view) => {
                self.store.close_popovers();
                if !self.store.config.youtube_axis_enabled {
                    return;
                }
                self.store.cover_flow_animating = false;
                if view != YtView::Cinema {
                    self.video_engine.stop(Some(window));
                }
                if self.store.yt_view != view || self.store.axis != AppAxis::YouTube {
                    self.last_ui_controls = None;
                }
                self.store.yt_view = view;
                self.select_axis(AppAxis::YouTube, cx);
            }
            ControlAction::LibraryTab(tab) => {
                self.store.close_popovers();
                self.video_engine.stop(Some(window));
                self.store.cover_flow_animating = false;
                if self.store.library_tab != tab
                    || self.store.music_view != MusicView::Library
                    || self.store.axis != AppAxis::Music
                {
                    self.last_ui_controls = None;
                }
                self.store.show_library_tab(tab);
                self.select_axis(AppAxis::Music, cx);
            }
            ControlAction::SettingsTab(tab) => {
                self.store.close_popovers();
                self.store.cover_flow_animating = false;
                self.store.settings_tab = tab;
                self.set_overlay(Some(Overlay::Settings));
            }
            ControlAction::Visualizer(mode) => {
                self.store.visualizer_mode = mode;
                self.remember_stage(cx);
            }
            ControlAction::Toggle(Overlay::Queue) | ControlAction::CloseOverlay
                if self.overlay() == Some(Overlay::Queue) =>
            {
                if views::stage::can_dock_queue(&self.store, window) {
                    self.store.stage_queue_open = false;
                }
                self.set_overlay(None);
                self.window_focus.focus(window, cx);
            }
            ControlAction::Toggle(Overlay::Queue)
                if views::stage::can_dock_queue(&self.store, window) =>
            {
                self.store.stage_queue_open =
                    self.overlay().is_some() || !self.store.stage_queue_open;
                self.close_overlays();
                self.window_focus.focus(window, cx);
            }
            ControlAction::Toggle(Overlay::HardwareSetup) if !self.store.hardware_setup_open => {
                self.open_hardware_setup(cx);
                self.window_focus.focus(window, cx);
            }
            ControlAction::Toggle(overlay) => {
                let open = self.overlay() == Some(overlay);
                self.set_overlay((!open).then_some(overlay));
                self.window_focus.focus(window, cx);
            }
            ControlAction::ToggleTalkTranslate => {
                self.store.talk_translate_open = !self.store.talk_translate_open;
                if self.store.talk_translate_open
                    && (self.store.axis != AppAxis::YouTube || self.store.yt_view != YtView::Cinema)
                    && self.store.playback.current_video.is_some()
                    && self.store.config.youtube_axis_enabled
                {
                    self.store.yt_view = YtView::Cinema;
                    self.select_axis(AppAxis::YouTube, cx);
                }
            }
            ControlAction::CloseOverlay => {
                if self.overlay().is_some() {
                    self.set_overlay(None);
                    self.window_focus.focus(window, cx);
                } else if window.is_fullscreen() {
                    self.window_action(WindowAction::ToggleFullscreen, window, cx);
                }
            }
            ControlAction::Auth(switch) => (self.store.on_open_auth)(switch),
            ControlAction::Window(action) => self.window_action(action, window, cx),
        }
        if in_first_run_setup && self.overlay() != Some(Overlay::HardwareSetup) {
            self.dismiss_hardware_setup(cx);
        }
        navigation::follow(&mut self.store);
        cx.notify();
    }

    /// Takes away what covers the page: a dialog, the search window, the mini player. The
    /// Copilot drawer sits beside the page and stays.
    pub(crate) fn uncover_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.store.close_popovers();
        while self.page_covered(window) {
            self.set_overlay(None);
        }
        if self.store.mini_mode {
            self.window_action(WindowAction::ToggleMini, window, cx);
        }
        cx.notify();
    }

    fn page_covered(&self, window: &Window) -> bool {
        !self.page_in_view(window) && self.overlay() != Some(Overlay::Copilot)
    }

    /// Nothing lies over the page. A drawer beside it leaves the page and its keys alone.
    fn page_in_view(&self, window: &Window) -> bool {
        self.overlay()
            .is_none_or(|top| top.is_drawer() && self.side_pane(window).is_some())
    }

    /// Walks the pages from a key or a mouse button. Going back first closes what covers the
    /// page.
    fn walk_pages(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.mini_mode {
            return;
        }
        match step {
            Step::Back if self.page_covered(window) => {
                self.dispatch(ControlAction::CloseOverlay, window, cx);
            }
            Step::Forward if self.page_covered(window) => {}
            Step::Back => {
                navigation::go_back(self, window, cx);
            }
            Step::Forward => {
                navigation::go_forward(self, window, cx);
            }
        }
    }

    /// Hears the back and forward buttons of a mouse wherever the pointer is.
    fn mouse_page_buttons(cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    let MouseButton::Navigate(direction) = event.button else {
                        return;
                    };
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    cx.stop_propagation();
                    let step = match direction {
                        NavigationDirection::Back => Step::Back,
                        NavigationDirection::Forward => Step::Forward,
                    };
                    let _ = view.update(cx, |app, cx| app.walk_pages(step, window, cx));
                });
            },
        )
        .absolute()
        .inset_0()
    }

    pub(crate) fn load_cached_image(
        &self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        self.artwork_cache
            .update(cx, |cache, cx| {
                ImageCache::load(cache, &Resource::Uri(url.to_string().into()), window, cx)
            })?
            .ok()
    }

    pub(crate) fn peek_cached_image(
        &self,
        url: &str,
        cx: &Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let resource = Resource::Uri(url.to_string().into());
        self.artwork_cache.read(cx).peek(&resource)
    }

    pub fn run_backend<F, Fut, T>(
        &self,
        operation: F,
        complete: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(Arc<dyn RytmBackend>) -> Fut + Send + 'static,
        Fut: Future<Output = BackendResult<T>> + Send + 'static,
        T: Send + 'static,
    {
        self.run_backend_with_err(operation, complete, |_, _| {}, cx);
    }

    pub(crate) fn run_backend_with_err<F, Fut, T>(
        &self,
        operation: F,
        complete: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        on_error: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(Arc<dyn RytmBackend>) -> Fut + Send + 'static,
        Fut: Future<Output = BackendResult<T>> + Send + 'static,
        T: Send + 'static,
    {
        let job = self.store.spawn_backend(operation);
        cx.spawn(async move |view, cx| {
            let outcome = job.await;
            let _ = view.update(cx, |app, cx| {
                match outcome {
                    Ok(Ok(value)) => complete(app, value, cx),
                    Ok(Err(rytm_server::BackendError::BadRequest(reason)))
                        if reason == "queue_changed" =>
                    {
                        let text = app.store.t(
                            "The queue changed. Choose the track again.",
                            "キューが変わりました。曲を選び直してください。",
                        );
                        app.store.toast("info", text);
                        on_error(app, cx);
                    }
                    Ok(Err(error)) => {
                        app.store.toast("error", error.to_string());
                        on_error(app, cx);
                    }
                    Err(error) => {
                        app.store.toast("error", error.to_string());
                        on_error(app, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn playback(&self, command: PlaybackCommand, cx: &mut Context<Self>) {
        self.run_backend(
            move |backend| async move { command.execute(&*backend).await },
            |_, _, _| {},
            cx,
        );
    }

    pub(crate) fn playback_with_err(
        &self,
        command: PlaybackCommand,
        on_error: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_backend_with_err(
            move |backend| async move { command.execute(&*backend).await },
            |_, _, _| {},
            on_error,
            cx,
        );
    }

    pub fn sync_chord_chart_for_current_track(&mut self, cx: &mut Context<Self>, transcribe: bool) {
        let Some(track_id) = self
            .store
            .playback
            .current_track
            .as_ref()
            .map(|track| track.id.clone())
        else {
            return;
        };
        let generation = self.store.begin_chord_chart_request(&track_id, transcribe);
        let expected_id = track_id.clone();
        let job = self.store.spawn_backend(move |backend| async move {
            backend.track_chord_chart(track_id, transcribe).await
        });
        cx.spawn(async move |view, cx| {
            let answer = match job.await {
                Ok(answer) => answer.map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = view.update(cx, |app, cx| {
                app.store
                    .finish_chord_chart_request(&expected_id, generation, answer);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks for an already stored chart, so it shows as soon as the track does.
    fn load_stored_chord_chart(&mut self, cx: &mut Context<Self>) {
        if self
            .store
            .playback
            .current_track
            .as_ref()
            .is_some_and(|track| self.store.chord_chart_request_needed(&track.id, false))
        {
            self.sync_chord_chart_for_current_track(cx, false);
        }
    }

    /// Reads the SheetSage2 status without reporting a failure, for views that only display it.
    pub fn refresh_sheetsage_status(&mut self, cx: &mut Context<Self>) {
        self.store.sheetsage_probed = true;
        let job = self
            .store
            .spawn_backend(|backend| async move { backend.sheetsage_status().await });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(status)) = job.await else {
                return;
            };
            let _ = view.update(cx, |app, cx| {
                app.store.sheetsage_status = Some(status);
                cx.notify();
            });
        })
        .detach();
    }

    /// Unlike `refresh_sheetsage_status`, this reports a failure, because the listener asked.
    pub(crate) fn run_sheetsage_command<F, Fut>(&self, command: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Arc<dyn RytmBackend>) -> Fut + Send + 'static,
        Fut: Future<Output = BackendResult<SheetSageStatus>> + Send + 'static,
    {
        self.run_backend(
            command,
            |app, status, _| app.store.sheetsage_status = Some(status),
            cx,
        );
    }

    pub(crate) fn open_hardware_setup(&mut self, cx: &mut Context<Self>) {
        self.store.hardware_diagnosis = None;
        self.set_overlay(Some(Overlay::HardwareSetup));
        self.refresh_hardware_diagnosis(cx);
    }

    pub(crate) fn refresh_hardware_diagnosis(&mut self, cx: &mut Context<Self>) {
        let generation = self.store.begin_hardware_diagnosis();
        let job = self
            .store
            .spawn_backend(|backend| async move { backend.hardware_diagnosis().await });
        cx.spawn(async move |view, cx| {
            let answer = match job.await {
                Ok(answer) => answer.map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = view.update(cx, |app, cx| {
                if app.store.finish_hardware_diagnosis(generation, answer) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Closes the setup and records that it was seen, so it does not open again at the next start.
    pub(crate) fn dismiss_hardware_setup(&mut self, cx: &mut Context<Self>) {
        if self.overlay() == Some(Overlay::HardwareSetup) {
            self.set_overlay(None);
        }
        if !self.store.config.hardware_setup_completed {
            self.run_hardware_setup_request(
                views::hardware_setup::dismiss_request(),
                |app, config, cx| app.apply_config(config, cx),
                |_, _| {},
                cx,
            );
        }
        cx.notify();
    }

    /// Runs one Apply at a time. Its answer closes only the opening of the setup it began in.
    pub(crate) fn apply_hardware_setup(
        &mut self,
        req: rytm_core::ApplyHardwareSetupRequest,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.store.begin_hardware_setup_apply() else {
            return;
        };
        self.run_hardware_setup_request(
            req,
            move |app, config, cx| {
                app.apply_config(config, cx);
                // Whatever Home still asked about the sound has its answer now.
                app.store.sound_card = None;
                if app.store.finish_hardware_setup_apply(session)
                    && app.overlay() == Some(Overlay::HardwareSetup)
                {
                    app.set_overlay(None);
                }
                app.run_backend(
                    |backend| async move { backend.audio_devices().await },
                    |app, devices, _| app.store.audio_output = devices,
                    cx,
                );
                app.refresh_sheetsage_status(cx);
                let message = app
                    .store
                    .t("Optimization applied.", "最適化を適用しました。");
                app.store.toast("info", message);
            },
            |app, _| app.store.hardware_setup_applying = false,
            cx,
        );
    }

    fn run_hardware_setup_request(
        &self,
        req: rytm_core::ApplyHardwareSetupRequest,
        complete: impl FnOnce(&mut Self, rytm_core::AppConfig, &mut Context<Self>) + 'static,
        on_error: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_backend_with_err(
            move |backend| async move {
                let _guard = views::settings::CONFIG_WRITE.lock().await;
                backend.apply_hardware_setup(req).await
            },
            complete,
            on_error,
            cx,
        );
    }

    pub(crate) fn sync_waveform_for_current_track(&mut self, cx: &mut Context<Self>, force: bool) {
        self.load_stored_chord_chart(cx);
        let Some(track_id) = self
            .store
            .playback
            .current_track
            .as_ref()
            .map(|track| track.id.clone())
        else {
            self.waveform_fetch_track_id = None;
            return;
        };
        if !rytm_core::is_valid_waveform_track_id(&track_id) {
            return;
        }
        if !force && self.waveform_fetch_track_id.as_deref() == Some(track_id.as_str()) {
            return;
        }
        if !force
            && self.store.waveform.as_ref().is_some_and(|wf| {
                wf.track_id == track_id
                    && wf.map.is_complete
                    && wf.map.version == rytm_core::WAVEFORM_VERSION
            })
        {
            self.waveform_fetch_track_id = Some(track_id);
            return;
        }
        self.waveform_fetch_track_id = Some(track_id.clone());
        self.waveform_fetch_seq = self.waveform_fetch_seq.wrapping_add(1);
        let expected_seq = self.waveform_fetch_seq;
        let expected_id = track_id.clone();
        let job = self
            .store
            .spawn_backend(move |backend| async move { backend.track_waveform(track_id).await });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(update))) = job.await else {
                return;
            };
            let _ = view.update(cx, |app, cx| {
                if app.waveform_fetch_seq == expected_seq
                    && app
                        .store
                        .playback
                        .current_track
                        .as_ref()
                        .is_some_and(|track| track.id == expected_id)
                    && app.store.apply_waveform_update(update)
                    && app.is_effectively_visible()
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn jump_to_next_climax(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.store.next_climax_jump() else {
            return false;
        };
        let target_ms = target.start_ms;
        self.store.reset_clock(target_ms);
        self.store.seed_waveform_seek(target_ms);
        self.playback(PlaybackCommand::Seek(target_ms), cx);
        cx.notify();
        true
    }

    pub(crate) fn remember_stage(&mut self, cx: &mut Context<Self>) {
        let Some(stage) = self.store.begin_stage_write() else {
            return;
        };
        self.run_backend_with_err(
            move |backend| async move {
                let _guard = views::settings::CONFIG_WRITE.lock().await;
                let mut config = backend.get_config().await?;
                config.stage = stage;
                Ok(backend.update_config(config).await?.stage)
            },
            |app, saved, cx| {
                app.store.finish_stage_write(Some(saved));
                app.remember_stage(cx);
            },
            |app, cx| {
                app.store.finish_stage_write(None);
                app.remember_stage(cx);
            },
            cx,
        );
    }

    pub(crate) fn remember_cinema(&mut self, cx: &mut Context<Self>) {
        let Some(cinema) = self.store.begin_cinema_write() else {
            return;
        };
        self.run_backend_with_err(
            move |backend| async move {
                let _guard = views::settings::CONFIG_WRITE.lock().await;
                let mut config = backend.get_config().await?;
                config.cinema = cinema;
                Ok(backend.update_config(config).await?.cinema)
            },
            |app, saved, cx| {
                app.store.finish_cinema_write(Some(saved));
                app.remember_cinema(cx);
            },
            |app, cx| {
                app.store.finish_cinema_write(None);
                app.remember_cinema(cx);
            },
            cx,
        );
    }

    pub fn set_waveform_fx_mode(&mut self, mode: WaveformFxMode, cx: &mut Context<Self>) {
        if self.store.config.waveform_fx_mode == mode {
            return;
        }
        self.store.config.waveform_fx_mode = mode;
        let effective = self.store.effective_waveform_fx(cx.reduce_motion());
        self.store.waveform_frame.fx_mode = effective;
        if effective == WaveformFxMode::Off {
            self.store.clear_waveform_transients();
        }
        self.waveform_fx_seq = self.waveform_fx_seq.wrapping_add(1);
        let expected_seq = self.waveform_fx_seq;
        self.run_backend(
            move |backend| async move {
                let _guard = views::settings::CONFIG_WRITE.lock().await;
                let mut config = backend.get_config().await?;
                config.waveform_fx_mode = mode;
                backend.update_config(config).await
            },
            move |app, config, cx| {
                if app.waveform_fx_seq == expected_seq {
                    app.apply_config(config, cx);
                }
            },
            cx,
        );
        cx.notify();
    }

    pub fn cycle_waveform_fx_mode(&mut self, cx: &mut Context<Self>) {
        let next = self.store.config.waveform_fx_mode.cycle_next();
        self.set_waveform_fx_mode(next, cx);
    }

    pub(crate) fn sync_lyrics_offset_for_current_track(&mut self, cx: &mut Context<Self>) {
        let Some(track_id) = self
            .store
            .playback
            .current_track
            .as_ref()
            .map(|track| track.id.clone())
        else {
            return;
        };
        if !self.store.lyrics_offset.needs_load(&track_id) {
            return;
        }
        self.store.lyrics_offset.begin_load(&track_id);
        self.lyrics_offset_seq = self.lyrics_offset_seq.wrapping_add(1);
        let expected_seq = self.lyrics_offset_seq;
        let expected_id = track_id.clone();
        let failed_id = track_id.clone();
        self.run_backend_with_err(
            move |backend| async move { backend.get_lyrics_offset(track_id).await },
            move |app, offset_ms, _| {
                if app.lyrics_offset_seq == expected_seq
                    && app
                        .store
                        .playback
                        .current_track
                        .as_ref()
                        .map(|track| track.id.as_str())
                        == Some(expected_id.as_str())
                {
                    app.store.lyrics_offset.finish_load(&expected_id, offset_ms);
                }
            },
            move |app, _| {
                if app.lyrics_offset_seq == expected_seq {
                    app.store.lyrics_offset.fail_load(&failed_id);
                }
            },
            cx,
        );
    }

    pub fn save_lyrics_offset(&mut self, offset_ms: i64, cx: &mut Context<Self>) {
        let clamped = offset_ms.clamp(-30_000, 30_000);
        self.lyrics_offset_seq = self.lyrics_offset_seq.wrapping_add(1);
        if let Some(track_id) = self
            .store
            .playback
            .current_track
            .as_ref()
            .map(|track| track.id.clone())
        {
            if let Some((id, offset)) = self.store.lyrics_offset.queue_save(&track_id, clamped) {
                self.flush_lyrics_offset_save(id, offset, cx);
            }
        } else {
            self.store.lyrics_offset.offset_ms = clamped;
        }
        cx.notify();
    }

    fn flush_lyrics_offset_save(
        &mut self,
        track_id: String,
        offset_ms: i64,
        cx: &mut Context<Self>,
    ) {
        let completed_id = track_id.clone();
        let failed_id = track_id.clone();
        self.run_backend_with_err(
            move |backend| async move { backend.set_lyrics_offset(track_id, offset_ms).await },
            move |app, _, cx| {
                if let Some((next_id, next_offset)) =
                    app.store.lyrics_offset.finish_save(&completed_id)
                {
                    app.flush_lyrics_offset_save(next_id, next_offset, cx);
                }
            },
            move |app, cx| {
                if let Some((next_id, next_offset)) =
                    app.store.lyrics_offset.finish_save(&failed_id)
                {
                    app.flush_lyrics_offset_save(next_id, next_offset, cx);
                }
            },
            cx,
        );
    }

    /// What is on top: a dialog before the drawer it was opened from.
    fn overlay(&self) -> Option<Overlay> {
        self.dialog().or_else(|| self.open_drawer())
    }

    fn dialog(&self) -> Option<Overlay> {
        [
            (self.store.palette_open, Overlay::Palette),
            (self.store.settings_open, Overlay::Settings),
            (self.store.shortcuts_open, Overlay::Shortcuts),
            (self.store.hardware_setup_open, Overlay::HardwareSetup),
            (self.new_playlist.is_some(), Overlay::NewPlaylist),
        ]
        .into_iter()
        .find_map(|(open, overlay)| open.then_some(overlay))
    }

    fn open_drawer(&self) -> Option<Overlay> {
        if self.store.copilot_open {
            Some(Overlay::Copilot)
        } else {
            self.store.queue_open.then_some(Overlay::Queue)
        }
    }

    fn close_overlays(&mut self) {
        while self.overlay().is_some() {
            self.set_overlay(None);
        }
    }

    /// Opens one of them, or takes away the one on top. A dialog leaves the drawer below it open,
    /// so the queue is still there after a search.
    fn set_overlay(&mut self, overlay: Option<Overlay>) {
        if self.overlay() != overlay {
            self.last_ui_controls = None;
        }
        if overlay == Some(Overlay::HardwareSetup) && !self.store.hardware_setup_open {
            self.store.hardware_setup_session = self.store.hardware_setup_session.wrapping_add(1);
        }
        if overlay.map_or(self.dialog().is_none(), Overlay::is_drawer) {
            self.store.copilot_open = overlay == Some(Overlay::Copilot);
            self.store.queue_open = overlay == Some(Overlay::Queue);
        }
        self.store.palette_open = overlay == Some(Overlay::Palette);
        self.store.settings_open = overlay == Some(Overlay::Settings);
        self.store.shortcuts_open = overlay == Some(Overlay::Shortcuts);
        self.store.hardware_setup_open = overlay == Some(Overlay::HardwareSetup);
        if overlay != Some(Overlay::NewPlaylist) {
            self.new_playlist = None;
        }
    }

    pub(crate) fn show_new_playlist(&mut self, dialog: NewPlaylist) {
        self.set_overlay(Some(Overlay::NewPlaylist));
        self.new_playlist = Some(dialog);
    }

    pub(crate) fn active_palette(&self) -> RytmThemePalette {
        self.applied_palette
    }

    pub(crate) fn sync_theme(&mut self, cx: &mut Context<Self>) {
        let state = &self.store.playback;
        let art = (state.current_track.is_some() || state.current_video.is_some())
            .then_some(&state.palette);
        let theme = RytmThemePalette::resolve(&self.store.config, art);
        if theme != self.applied_palette {
            sync_gpui_theme(&theme, cx);
            self.applied_palette = theme;
        }
    }

    pub(crate) fn sync_dwm_backdrop(&mut self, window: &Window) {
        let dark = self.applied_palette.dark;
        if self.last_dwm_dark == Some(dark) {
            return;
        }
        self.last_dwm_dark = Some(dark);
        if let Some(raw) = hwnd(window)
            && let Err(error) = rytm_win::dwm::apply_windows_backdrop(raw, dark)
        {
            tracing::debug!(%error, dark, "DWM backdrop update failed");
        }
    }

    pub(crate) fn flush_toast_notifications(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending: Vec<_> = self
            .store
            .toasts
            .iter()
            .filter(|toast| toast.seq > self.last_pushed_toast_seq)
            .map(|toast| (toast.seq, toast.level.clone(), toast.message.clone()))
            .collect();
        for (seq, level, message) in pending {
            self.last_pushed_toast_seq = seq;
            let note = match level.as_str() {
                "error" => Notification::error(message),
                "warn" | "warning" => Notification::warning(message),
                "success" => Notification::success(message),
                _ => Notification::info(message),
            };
            window.push_notification(note, cx);
        }
    }

    pub(crate) fn note_hidden_or_minimized(&mut self) {
        self.hidden_since.get_or_insert_with(Instant::now);
    }

    pub(crate) fn clear_hibernate_idle(&mut self) {
        self.hidden_since = None;
        self.hibernated = false;
    }

    pub(crate) fn maybe_hibernate_after_idle(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.hibernated
            && self
                .hidden_since
                .is_some_and(|since| since.elapsed() >= HIBERNATE_IDLE_DURATION)
        {
            self.hibernate(window, cx);
        }
    }

    pub(crate) fn hibernate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hibernated = true;
        self.glass.clear(cx);
        self.video_engine.stop(Some(window));
        self.last_ui_controls = None;
        self.store.spectrum_peaks = [0.0; 64];
        self.store.spectrum_smooth = [0.0; 64];
        self.store.clear_waveform_transients();
        let mut keep_keys = Vec::new();
        let active_cover = match self.store.axis {
            AppAxis::Music => self
                .store
                .playback
                .current_track
                .as_ref()
                .map(|track| track.thumbnail_url.as_str()),
            AppAxis::YouTube => self
                .store
                .playback
                .current_video
                .as_ref()
                .map(|video| video.thumbnail_url.as_str()),
        };
        if let Some(cover) = active_cover.filter(|s| !s.is_empty()) {
            for url in [
                crate::http_client::image_url(cover),
                crate::http_client::card_thumbnail_url(cover),
                crate::http_client::hero_cover_url(cover),
            ]
            .into_iter()
            .flatten()
            {
                let resource = Resource::Uri(gpui::SharedUri::from(url));
                keep_keys.push(hash(&resource));
            }
        }
        let dropped = self.artwork_cache.update(cx, |cache, cx| {
            cache.drop_non_active(&keep_keys, Some(window), cx)
        });
        if dropped > 0 {
            tracing::debug!(dropped, "hibernated non-active decoded artwork images");
        }
    }

    fn record_window_placement(&mut self, window: &Window, cx: &mut Context<Self>) {
        if window.is_fullscreen() {
            return;
        }
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Fullscreen(_) => return,
        };
        let Some(next_wp) = next_window_placement(
            &self.store.config.window_placement,
            crate::rect_from_bounds(bounds),
            maximized,
            self.store.mini_mode,
        ) else {
            return;
        };
        self.store.config.window_placement = next_wp;
        self.placement_save_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(PLACEMENT_SAVE_DEBOUNCE)
                .await;
            cx.update(|cx| {
                let _ = view.update(cx, |app, _| {
                    let placement = app.store.config.window_placement.clone();
                    app.store.spawn_backend(|backend| async move {
                        let _guard = views::settings::CONFIG_WRITE.lock().await;
                        let mut config = backend.get_config().await?;
                        config.window_placement = placement;
                        backend.update_config(config).await
                    });
                });
            });
        }));
    }

    /// Whether a plain key is a shortcut right now. Key-down asks this, and so does a key the
    /// player still holds down, because the focus can move before the key comes up.
    pub(crate) fn shortcuts_focused(&self, window: &mut Window, cx: &mut App) -> bool {
        KeyFocus {
            text_input: window.has_focused_input(cx),
            window: self.window_focus.is_focused(window),
            own_control: window
                .context_stack()
                .last()
                .is_some_and(|context| context.contains(SHORTCUT_CONTEXT)),
        }
        .takes_shortcuts()
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let mods = key.modifiers;
        let focused_input = window.focused_input(cx);
        let input_focused = focused_input.is_some();
        let input_composing = focused_input.as_ref().is_some_and(|state| {
            state.as_input().is_some_and(|s| s.read(cx).is_composing())
                || state
                    .as_textarea()
                    .is_some_and(|s| s.read(cx).is_composing())
                || state.as_editor().is_some_and(|s| s.read(cx).is_composing())
        });
        if event.prefer_character_input || input_composing {
            return;
        }

        // Allow Ctrl+K, Ctrl+J, and non-IME Escape on overlays/popovers even when an input holds focus.
        if key.key == "escape" && !mods.control && !mods.alt && !mods.platform {
            if matches!(self.overlay(), None | Some(Overlay::Queue))
                && views::stage::queue_visible(&self.store, window)
                && views::stage::queue_filter::close(self, window, cx)
            {
                cx.stop_propagation();
                return;
            }
            if self.overlay().is_some()
                || self.store.theme_popover_open
                || self.store.account_popover_open
                || self.store.speed_popover_open
                || self.store.sleep_popover_open
            {
                self.store.close_popovers();
                self.dispatch(ControlAction::CloseOverlay, window, cx);
                cx.stop_propagation();
            } else if !input_focused && views::cinema::handle_watch_key(self, event, window, cx) {
                cx.stop_propagation();
            } else if !input_focused && window.is_fullscreen() {
                self.dispatch(ControlAction::CloseOverlay, window, cx);
                cx.stop_propagation();
            } else if !input_focused && self.watching_video() && self.store.cinema_theater {
                self.store.cinema_theater = false;
                cx.notify();
                cx.stop_propagation();
            } else if !input_focused && self.store.focus_mode {
                self.store.focus_mode = false;
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        let chapter_chord =
            self.watching_video() && views::cinema::is_chapter_chord(&key.key, mods);
        if !chapter_chord
            && let Some(step) = page_step(&key.key, mods, input_focused, cfg!(target_os = "macos"))
        {
            if !event.is_held {
                self.walk_pages(step, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        let primary = primary_modifier(mods, cfg!(target_os = "macos"));
        if primary {
            if !mods.shift
                && key.key.eq_ignore_ascii_case("f")
                && !self.store.mini_mode
                && matches!(self.overlay(), None | Some(Overlay::Queue))
                && (!input_focused || views::stage::queue_visible(&self.store, window))
            {
                if !event.is_held {
                    self.store.close_popovers();
                    if !views::stage::queue_visible(&self.store, window) {
                        self.dispatch(ControlAction::Toggle(Overlay::Queue), window, cx);
                    }
                    if !self.store.playback.queue.items.is_empty() {
                        views::stage::queue_filter::open(self, window, cx);
                    }
                }
                cx.stop_propagation();
                return;
            }
            let cinema =
                self.store.axis == AppAxis::YouTube && self.store.yt_view == YtView::Cinema;
            if let Some(action) = command_toggle(&key.key, mods.shift, cinema, event.is_held) {
                self.dispatch(action, window, cx);
                cx.stop_propagation();
                return;
            }
        }

        if event.prefer_character_input || !self.shortcuts_focused(window, cx) {
            return;
        }
        if !chapter_chord && (mods.alt || (mods.platform && !primary) || mods.function) {
            return;
        }
        if primary && mods.shift {
            if key.key.eq_ignore_ascii_case("c") && self.page_in_view(window) {
                if !event.is_held {
                    self.copy_playback_link(cx);
                }
                cx.stop_propagation();
                return;
            }
            if key.key.eq_ignore_ascii_case("g") {
                if !event.is_held {
                    use rytm_core::GlassMode;
                    let next = match self.store.config.glass_mode {
                        GlassMode::Off => GlassMode::Clear,
                        GlassMode::Clear => GlassMode::Dark,
                        GlassMode::Dark => GlassMode::Off,
                    };
                    titlebar::set_glass_mode(self, next, cx);
                }
                cx.stop_propagation();
            }
            return;
        }
        let (key_name, modifier) = if key.key_char.as_deref() == Some("?") && !primary {
            ("?", Modifier::None)
        } else {
            (
                key.key.as_str(),
                if mods.shift {
                    Modifier::Shift
                } else if primary {
                    Modifier::Control
                } else {
                    Modifier::None
                },
            )
        };
        if modifier == Modifier::None && key_name == "/" && self.page_in_view(window) {
            if !event.is_held {
                self.dispatch(ControlAction::Toggle(Overlay::Palette), window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if (modifier != Modifier::Control || chapter_chord)
            && views::cinema::handle_watch_key(self, event, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if key_name == "v" && modifier == Modifier::None && self.page_in_view(window) {
            if !event.is_held {
                self.open_current_video(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if let Some(shortcut) = SHORTCUTS
            .iter()
            .find(|item| item.key == key_name && item.modifier == modifier)
        {
            if matches!(shortcut.label, Text::Next | Text::Previous)
                && self.store.axis != AppAxis::Music
            {
                return;
            }
            if !event.is_held
                || matches!(
                    shortcut.action,
                    ControlAction::Playback(
                        PlaybackCommand::SeekBy(_) | PlaybackCommand::VolumeBy(_)
                    )
                )
            {
                self.dispatch(shortcut.action, window, cx);
            }
            cx.stop_propagation();
        }
    }

    /// Key releases matter to one shortcut. Space on a video plays or pauses on the way up,
    /// because holding it is the 2x hold.
    fn key_up(&mut self, event: &gpui::KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if views::cinema::handle_watch_key_up(self, event, window, cx) {
            cx.stop_propagation();
        }
    }

    pub(crate) fn signal(
        &mut self,
        signal: GpuiSignal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match signal {
            GpuiSignal::Window(action) => self.window_action(action, window, cx),
            GpuiSignal::ConfigChanged(config) => {
                // Dropping a replacement file can leave the source set to "local".
                if self.store.config.custom_theme == config.custom_theme {
                    self.refresh_wallpaper(cx);
                }
                self.apply_config(*config, cx);
            }
        }
        cx.notify();
    }

    pub fn window_action(
        &mut self,
        action: WindowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            WindowAction::Show => {
                set_visible(window, true);
                self.visible = true;
                self.clear_hibernate_idle();
            }
            WindowAction::Hide => {
                self.note_hidden_or_minimized();
                self.video_engine.stop(Some(window));
                set_visible(window, false);
                self.visible = false;
            }
            WindowAction::Minimize => {
                self.note_hidden_or_minimized();
                self.video_engine.stop(Some(window));
                window.minimize_window();
            }
            WindowAction::Close if self.tray_available => {
                self.window_action(WindowAction::Hide, window, cx)
            }
            WindowAction::Quit | WindowAction::Close => {
                self.video_engine.stop(Some(window));
                cx.quit();
            }
            WindowAction::ToggleMini => {
                if window.is_fullscreen() {
                    return;
                }
                if !self.store.mini_mode {
                    self.video_engine.stop(Some(window));
                    self.store.cover_flow_animating = false;
                }
                let target_size = if self.store.mini_mode {
                    self.normal_size
                } else {
                    self.normal_size = window.window_bounds().get_bounds().size;
                    MINI_SIZE
                };
                window.resize(target_size);
                clamp_resized_window_origin(window, target_size, cx);
                self.store.mini_mode = !self.store.mini_mode;
                self.last_ui_controls = None;
                set_topmost(window, self.store.mini_mode);
                let closes_first_run_setup = self.overlay() == Some(Overlay::HardwareSetup)
                    && !self.store.config.hardware_setup_completed;
                self.close_overlays();
                if closes_first_run_setup {
                    self.dismiss_hardware_setup(cx);
                }
                self.window_focus.focus(window, cx);
                self.window_action(WindowAction::Show, window, cx);
            }
            WindowAction::ToggleFullscreen => {
                if self.store.mini_mode {
                    return;
                }
                window.toggle_fullscreen();
                cx.notify();
            }
        }
    }

    pub(crate) fn receive_ui_command(
        &mut self,
        request_id: String,
        action: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let limit = action
            .get("maxElements")
            .and_then(Value::as_u64)
            .unwrap_or(120)
            .clamp(1, 500) as usize;
        let kind = action
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind == "wait" {
            let ms = action
                .get("ms")
                .and_then(Value::as_u64)
                .unwrap_or(300)
                .min(5000);
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
                let updated = view.update(cx, |app, _| {
                    let snapshot = app.ui_snapshot(limit);
                    let payload = json!({
                        "request_id": request_id,
                        "ok": true,
                        "result": {"waitedMs": ms},
                        "snapshot": snapshot,
                    });
                    (app.store.server_state.backend.clone(), payload)
                });
                if let Ok((backend, payload)) = updated
                    && let Err(error) = backend.ui_submit_command_result(payload).await
                {
                    tracing::warn!(%error, "failed to acknowledge native UI wait command");
                }
            })
            .detach();
            return;
        }
        if kind == "navigate" {
            match self.resolve_navigate_target(&action) {
                Ok((axis, view, target)) if axis != self.store.axis => {
                    self.store.begin_axis_move(self.store.axis);
                    let job = self.store.spawn_backend(move |backend| async move {
                        backend.switch_axis(axis).await
                    });
                    let view_name = view.to_string();
                    let revision = self.store.pages.revision();
                    cx.spawn(async move |view_handle, cx| {
                        let outcome = job.await;
                        let updated = view_handle.update(cx, |app, cx| {
                            let confirmed = outcome.as_ref().ok().and_then(|o| o.as_ref().ok());
                            app.store
                                .finish_axis_move(confirmed.map(|snap| snap.axis_revision));
                            let payload = match outcome {
                                Ok(Ok(snap)) if app.store.pages.revision() == revision => {
                                    app.store.close_popovers();
                                    app.video_engine.stop(None);
                                    app.store.cover_flow_animating = false;
                                    app.last_ui_controls = None;
                                    app.store.axis = axis;
                                    app.store.set_playback(snap);
                                    match target {
                                        ControlAction::Music(v) => app.store.music_view = v,
                                        ControlAction::YouTube(v) => app.store.yt_view = v,
                                        ControlAction::LibraryTab(t) => app.store.show_library_tab(t),
                                        _ => {}
                                    }
                                    navigation::follow(&mut app.store);
                                    cx.notify();
                                    let snapshot = app.ui_snapshot(limit);
                                    json!({
                                        "request_id": request_id,
                                        "ok": true,
                                        "result": {"axis": axis, "view": view_name},
                                        "snapshot": snapshot,
                                    })
                                }
                                Ok(Ok(_)) => json!({
                                    "request_id": request_id,
                                    "ok": false,
                                    "error": "Navigation superseded",
                                    "snapshot": app.ui_snapshot(limit),
                                }),
                                Ok(Err(error)) => {
                                    let snapshot = app.ui_snapshot(limit);
                                    json!({
                                        "request_id": request_id,
                                        "ok": false,
                                        "error": error.to_string(),
                                        "snapshot": snapshot,
                                    })
                                }
                                Err(error) => {
                                    let snapshot = app.ui_snapshot(limit);
                                    json!({
                                        "request_id": request_id,
                                        "ok": false,
                                        "error": error.to_string(),
                                        "snapshot": snapshot,
                                    })
                                }
                            };
                            (app.store.server_state.backend.clone(), payload)
                        });
                        if let Ok((backend, payload)) = updated
                            && let Err(error) = backend.ui_submit_command_result(payload).await
                        {
                            tracing::warn!(%error, "failed to acknowledge native UI navigate command");
                        }
                    })
                    .detach();
                    return;
                }
                Ok((axis, view, target)) => {
                    self.dispatch(target, window, cx);
                    let snapshot = self.ui_snapshot(limit);
                    let payload = json!({"request_id": request_id, "ok": true, "result": {"axis": axis, "view": view}, "snapshot": snapshot});
                    self.store.spawn_backend(move |backend| async move {
                        if let Err(error) = backend.ui_submit_command_result(payload).await {
                            tracing::warn!(%error, "failed to acknowledge native UI command");
                        }
                    });
                    return;
                }
                Err(error) => {
                    let snapshot = self.ui_snapshot(limit);
                    let payload = json!({"request_id": request_id, "ok": false, "error": error, "snapshot": snapshot});
                    self.store.spawn_backend(move |backend| async move {
                        if let Err(error) = backend.ui_submit_command_result(payload).await {
                            tracing::warn!(%error, "failed to acknowledge native UI command");
                        }
                    });
                    return;
                }
            }
        }
        let controls = self.visible_controls();
        let outcome = match kind {
            "snapshot" => Ok(json!({"count": controls.len().min(limit)})),
            "click" => match resolve_click_control(
                &action,
                &controls,
                self.last_ui_controls.as_ref(),
                |label| self.store.tr(label),
            ) {
                Ok(target) => {
                    self.dispatch(target.action, window, cx);
                    Ok(json!({"id": target.id}))
                }
                Err(error) => Err(error),
            },
            _ => Err("This action is unavailable in the native shell"),
        };

        let snapshot = self.ui_snapshot(limit);
        let payload = match outcome {
            Ok(result) => {
                json!({"request_id": request_id, "ok": true, "result": result, "snapshot": snapshot})
            }
            Err(error) => {
                json!({"request_id": request_id, "ok": false, "error": error, "snapshot": snapshot})
            }
        };
        self.store.spawn_backend(move |backend| async move {
            if let Err(error) = backend.ui_submit_command_result(payload).await {
                tracing::warn!(%error, "failed to acknowledge native UI command");
            }
        });
    }

    fn resolve_navigate_target<'a>(
        &self,
        action: &'a Value,
    ) -> Result<(AppAxis, &'a str, ControlAction), &'static str> {
        let axis = match action.get("axis").and_then(Value::as_str) {
            Some("music" | "ytm") => AppAxis::Music,
            Some("youtube" | "yt" | "cinema") => AppAxis::YouTube,
            Some(_) => return Err("Unknown axis"),
            None => self.store.axis,
        };
        let view = action.get("view").and_then(Value::as_str).unwrap_or("home");
        if axis == AppAxis::YouTube && !self.store.config.youtube_axis_enabled {
            return Err("YouTube is disabled");
        }
        let target = match (axis, view) {
            (AppAxis::Music, "home") => ControlAction::Music(MusicView::Home),
            (AppAxis::Music, "explore") => ControlAction::Music(MusicView::Explore),
            (AppAxis::Music, "discover") => ControlAction::Music(MusicView::Discover),
            (AppAxis::Music, "library") => ControlAction::Music(MusicView::Library),
            (AppAxis::Music, "liked") => ControlAction::LibraryTab(LibraryTab::Liked),
            (AppAxis::Music, "playlists") => ControlAction::LibraryTab(LibraryTab::Playlists),
            (AppAxis::Music, "history") => ControlAction::LibraryTab(LibraryTab::History),
            (AppAxis::Music, "stage" | "lyrics") => ControlAction::Music(MusicView::Stage),
            (AppAxis::Music, "eq") => ControlAction::Music(MusicView::Eq),
            (AppAxis::Music, "search") => ControlAction::Music(MusicView::Search),
            (AppAxis::YouTube, "home") => ControlAction::YouTube(YtView::Home),
            (AppAxis::YouTube, "watch" | "cinema") => ControlAction::YouTube(YtView::Cinema),
            (AppAxis::YouTube, "subscriptions" | "subs") => {
                ControlAction::YouTube(YtView::Subscriptions)
            }
            (AppAxis::YouTube, "watch-later") => ControlAction::YouTube(YtView::WatchLater),
            (AppAxis::YouTube, "search") => ControlAction::YouTube(YtView::Search),
            _ => return Err("Unknown native view"),
        };
        Ok((axis, view, target))
    }

    fn visible_controls(&self) -> SmallVec<[Control; 16]> {
        let mut controls = SmallVec::new();
        if let Some(overlay) = self.overlay() {
            controls.push(CLOSE_OVERLAY);
            if overlay == Overlay::Settings {
                controls.push(self.auth_control());
            }
            if overlay == Overlay::Palette {
                controls.extend(self.sidebar_controls());
            }
            return controls;
        }
        if self.store.mini_mode {
            controls.push(MINI_CONTROL);
        } else if self.show_sidebar() {
            controls.extend(self.sidebar_controls());
        }
        if self.watching_video() && !self.store.mini_mode {
            controls.push(self.dock_controls()[1]);
        } else {
            controls.extend(self.dock_controls());
        }
        controls
    }

    fn ui_snapshot(&mut self, limit: usize) -> Value {
        let view = match self.store.axis {
            AppAxis::Music => match self.store.music_view {
                MusicView::Home => "home",
                MusicView::Explore => "explore",
                MusicView::Discover => "discover",
                MusicView::Library => "library",
                MusicView::Stage => "stage",
                MusicView::Eq => "eq",
                MusicView::Search => "search",
                MusicView::Artist => "artist",
                MusicView::Album => "album",
            },
            AppAxis::YouTube => match self.store.yt_view {
                YtView::Home => "home",
                YtView::Cinema => "cinema",
                YtView::Subscriptions => "subscriptions",
                YtView::WatchLater => "watch-later",
                YtView::Search => "search",
            },
        };
        let captured: Vec<Control> = self
            .visible_controls()
            .iter()
            .take(limit)
            .copied()
            .collect();
        let elements: Vec<_> = captured
            .iter()
            .enumerate()
            .map(|(index, control)| {
                let label = self.store.tr(control.label);
                json!({"ref": index + 1, "role": "button", "tag": "button", "id": control.id,
                "label": label, "text": label, "disabled": false, "dataset": {}})
            })
            .collect();
        self.ui_snapshot_seq = self.ui_snapshot_seq.wrapping_add(1);
        self.last_ui_controls = Some((self.ui_snapshot_seq, captured));
        let track = self
            .store
            .playback
            .current_track
            .as_ref()
            .map(|track| (&track.title, &track.artist));
        let video = self
            .store
            .playback
            .current_video
            .as_ref()
            .map(|video| (&video.title, &video.channel));
        json!({"snapshotSeq": self.ui_snapshot_seq, "snapshot_seq": self.ui_snapshot_seq, "axis": self.store.axis, "view": view, "title": "UltraFastYT",
            "nowPlaying": track.or(video).map(|(title, artist)| json!({"title": title, "artist": artist})),
            "elements": elements})
    }

    pub fn apply_config(&mut self, config: rytm_core::AppConfig, cx: &mut Context<Self>) {
        let locale = self.store.locale;
        let wallpaper_changed = self.store.config.custom_theme != config.custom_theme;
        self.store.set_config(config);
        if self.store.locale != locale {
            self.refresh_search_labels = true;
            self.last_ui_controls = None;
        }
        let effective = self.store.effective_waveform_fx(cx.reduce_motion());
        self.store.waveform_frame.fx_mode = effective;
        if effective == WaveformFxMode::Off {
            self.store.clear_waveform_transients();
        }
        self.sync_theme(cx);
        if wallpaper_changed {
            self.refresh_wallpaper(cx);
        }
    }

    fn refresh_wallpaper(&mut self, cx: &mut Context<Self>) {
        self.wallpaper_task = None;
        let custom = &self.store.config.custom_theme;
        if !custom.enabled || custom.wallpaper_source.as_deref() != Some("local") {
            if let Some(old) = self.wallpaper.take() {
                cx.drop_image(old, None);
            }
            return;
        }
        let runtime = self.store.runtime.clone();
        let job = self
            .store
            .spawn_backend(|backend| async move { backend.load_wallpaper().await });
        self.wallpaper_task = Some(cx.spawn(async move |view, cx| {
            let wallpaper = match job.await {
                Ok(Ok((bytes, mime)))
                    if !bytes.is_empty()
                        && matches!(
                            mime.as_str(),
                            "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/bmp"
                        ) =>
                {
                    runtime
                        .spawn_blocking(move || decode_wallpaper_render_image(&bytes))
                        .await
                        .ok()
                        .flatten()
                }
                _ => None,
            };
            let _ = view.update(cx, |app, cx| {
                if let Some(old) = std::mem::replace(&mut app.wallpaper, wallpaper) {
                    cx.drop_image(old, None);
                }
                cx.notify();
            });
        }));
    }

    fn wallpaper_source(&self) -> Option<ImageSource> {
        let custom = &self.store.config.custom_theme;
        if !custom.enabled {
            return None;
        }
        let source = custom.wallpaper_source.as_deref()?;
        if source == "local" {
            self.wallpaper.clone().map(Into::into)
        } else {
            image_url(source).map(Into::into)
        }
    }

    pub fn drop_files(&self, paths: Vec<PathBuf>) {
        (self.store.on_drop_files)(paths);
    }

    /// Border and background of a panel that lies over the page.
    fn panel_style(&self, cx: &App) -> (gpui::Hsla, gpui::Background) {
        let mode = self.store.config.glass_mode;
        if mode.is_glass() {
            (
                crate::glass::edge(mode).into(),
                crate::glass::surface(&self.applied_palette, mode, crate::glass::Surface::Overlay),
            )
        } else {
            (cx.theme().border, cx.theme().popover.into())
        }
    }

    /// The Copilot or the queue. It stands beside the page or lies over it, see
    /// [`Self::side_pane`], and leaves the title bar and the dock alone.
    fn drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        match self.open_drawer()? {
            Overlay::Copilot => Some(views::copilot::render(self, window, cx).into_any_element()),
            Overlay::Queue => Some(self.queue_drawer(window, cx)),
            _ => None,
        }
    }

    fn queue_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let close_btn = control_button(CLOSE_OVERLAY, self, cx).into_any_element();
        let queue_title = views::stage::queue_heading(self, cx);
        let (border_c, popover_c) = self.panel_style(cx);
        let queue_body = views::stage::render_queue_drawer(self, window, cx);
        let beside = self.side_pane(window);
        let pane = div()
            .id("queue-overlay")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(beside.unwrap_or(360.0)))
            .max_w_full()
            .h_full()
            .min_h_0()
            .p_4()
            .border_l_1()
            .border_color(border_c)
            .bg(popover_c)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .pb_3()
                    .child(queue_title)
                    .child(close_btn),
            )
            .child(queue_body);
        if beside.is_some() {
            return pane.into_any_element();
        }
        div()
            .id("queue-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .justify_end()
            .bg(gpui::rgba(0x00000055))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::CloseOverlay, window, cx);
                }),
            )
            .child(pane)
            .into_any_element()
    }
}

impl Render for UltraFastApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notification = &cx.theme().notification;
        let available =
            window.viewport_size().width - notification.margins.left - notification.margins.right;
        let width = available
            .max(px(1.))
            .min(gpui_component::notification::NotificationSettings::default().width);
        if width != notification.width {
            gpui_component::Theme::global_mut(cx).notification.width = width;
        }
        if std::mem::take(&mut self.refresh_search_labels) {
            for (input, label) in [
                (&self.store.palette_input, Text::SearchOrPaste),
                (&self.store.cinema_search_input, Text::SearchYouTube),
                (&self.store.new_playlist_input, Text::NewPlaylistName),
            ] {
                if let Some(input) = input {
                    input.update(cx, |input, cx| {
                        input.set_placeholder(self.store.tr(label), window, cx);
                    });
                }
            }
            if let Some(input) = &self.store.copilot_input {
                input.update(cx, |input, cx| {
                    input.set_placeholder(self.store.tr(Text::AskCopilot), window, cx);
                });
            }
        }
        self.artwork_cache
            .update(cx, |cache, _| cache.begin_frame());
        self.store.fullscreen = window.is_fullscreen();
        navigation::follow(&mut self.store);
        navigation::refresh_remote_page(self, cx);
        views::cinema::sync_interactions(self, window, cx);
        if self.store.axis != AppAxis::Music || self.store.music_view != MusicView::Stage {
            self.store.focus_mode = false;
        }
        if self.store.mini_mode || !views::stage::queue_visible(&self.store, window) {
            self.queue_scroll_target = None;
            views::stage::queue_filter::reset(window, cx);
        }
        let window_hidden = !self.visible || is_window_minimized(window);
        if window_hidden {
            self.video_engine.stop(Some(window));
        }
        let mode = self.store.config.glass_mode;
        let show_glass = !window_hidden && crate::glass::glass_mode(self).is_some();
        if show_glass || mode == rytm_core::GlassMode::Off {
            self.glass.set_mode(mode, cx);
        }
        let reading_surface = show_glass
            && match self.store.axis {
                AppAxis::YouTube => self.watching_video(),
                AppAxis::Music => matches!(
                    self.store.music_view,
                    MusicView::Library
                        | MusicView::Eq
                        | MusicView::Explore
                        | MusicView::Discover
                        | MusicView::Artist
                        | MusicView::Album
                ),
            };
        let mut shell = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .image_cache(self.artwork_cache.clone())
            .when(show_glass, |shell| {
                shell.child(self.glass.render(
                    &self.store,
                    &self.applied_palette,
                    cx.reduce_motion(),
                ))
            })
            .track_focus(&self.window_focus)
            .text_color(cx.theme().foreground)
            .on_key_down(cx.listener(Self::key_down))
            // On the way down, so that whatever has the focus by then cannot keep the release
            // of a Space press that the player took.
            .capture_key_up(cx.listener(Self::key_up))
            .on_drop(cx.listener(|app, paths: &ExternalPaths, _, _| {
                app.drop_files(paths.paths().to_vec())
            }))
            .child(Self::mouse_page_buttons(cx));
        if self.store.mini_mode {
            shell = shell
                .child(views::mini_player::render(self, window, cx))
                .children(self.drawer(window, cx));
        } else {
            let main = match self.store.axis {
                AppAxis::Music => views::music_view(self.store.music_view, self, window, cx),
                AppAxis::YouTube => views::yt_view(self.store.yt_view, self, window, cx),
            };
            let drawer = self.drawer(window, cx);
            if !self.store.fullscreen && !self.store.focus_mode {
                shell = shell.child(titlebar::render(self, window, cx));
            }
            shell = shell
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .when_some(self.wallpaper_source(), |view, source| {
                            let fit = match self.store.config.custom_theme.wallpaper_fit.as_str() {
                                "contain" => ObjectFit::Contain,
                                "stretch" => ObjectFit::Fill,
                                _ => ObjectFit::Cover,
                            };
                            view.child(
                                img(source)
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .object_fit(fit)
                                    .opacity(
                                        (if show_glass { 0.24 } else { 1.0 })
                                            * finite_clamped_alpha(
                                                self.store.config.custom_theme.wallpaper_alpha,
                                                0.0,
                                                1.0,
                                                rytm_core::CustomThemeConfig::default()
                                                    .wallpaper_alpha,
                                            ),
                                    ),
                            )
                        })
                        .when(self.show_sidebar(), |view| {
                            view.child(sidebar::render(self, window, cx))
                        })
                        .child(
                            div()
                                .relative()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .when(reading_surface, |view| {
                                    view.bg(gpui::rgb(self.applied_palette.canvas).alpha(0.56))
                                })
                                .child(main),
                        )
                        .children(drawer),
                )
                .when(
                    !self.store.fullscreen && !self.store.focus_mode && !self.watching_video(),
                    |view| view.child(dock::render(self, window, cx)),
                );
        }
        if let Some(overlay) = self.overlay() {
            match overlay {
                // Drawn with the page.
                Overlay::Copilot | Overlay::Queue => {}
                Overlay::Palette => {
                    shell = shell.child(views::palette::render(self, window, cx));
                }
                Overlay::Settings => {
                    shell = shell.child(views::settings::render(self, window, cx));
                }
                Overlay::HardwareSetup => {
                    shell = shell.child(views::hardware_setup::render(self, window, cx));
                }
                Overlay::NewPlaylist => {
                    shell = shell.children(track_menu::new_playlist::render(self, cx));
                }
                Overlay::Shortcuts => {
                    let close_btn = control_button(CLOSE_OVERLAY, self, cx).into_any_element();
                    let lists = if window.viewport_size().width >= px(960.0) {
                        2
                    } else {
                        1
                    };
                    let body = views::shortcuts(self, lists, cx).into_any_element();
                    let shortcut_title = self.store.tr(Text::Shortcuts);
                    let (border_c, popover_c) = self.panel_style(cx);
                    shell = shell.child(
                        div()
                            .id("shortcuts-backdrop")
                            .occlude()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui::rgba(0x00000077))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|app, _, window, cx| {
                                    app.dispatch(ControlAction::CloseOverlay, window, cx);
                                }),
                            )
                            .child(
                                div()
                                    .id("shortcuts-modal")
                                    .w(px(if lists == 2 { 880.0 } else { 460.0 }))
                                    .max_w_full()
                                    .max_h(px((f32::from(window.viewport_size().height) - 48.0)
                                        .clamp(160.0, 680.0)))
                                    .overflow_y_scroll()
                                    .p_6()
                                    .rounded(px(self.applied_palette.radius_large as f32))
                                    .border_1()
                                    .border_color(border_c)
                                    .bg(popover_c)
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .items_center()
                                            .pb_3()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(shortcut_title),
                                            )
                                            .child(close_btn),
                                    )
                                    .child(body),
                            ),
                    );
                }
            }
        }
        shell.children(track_menu::layer(self, cx))
    }
}

#[derive(Debug, Clone, Copy)]
struct VisualTickerState {
    visible: bool,
    playing: bool,
    cinema_active: bool,
    music_axis: bool,
    music_visual_surface: bool,
    mini_mode: bool,
    effective_fx: WaveformFxMode,
    visualizer_active: bool,
    reduce_motion: bool,
    loading_anim: bool,
    cover_flow_anim: bool,
}

fn visual_ticker_delay_ms(state: VisualTickerState) -> u64 {
    if !state.visible {
        return 350;
    }
    if state.cover_flow_anim || state.loading_anim {
        return 16;
    }
    if state.playing {
        let fx_active = state.effective_fx != WaveformFxMode::Off;
        if state.cinema_active
            || (!state.reduce_motion
                && state.music_visual_surface
                && (fx_active || state.visualizer_active))
        {
            return 16;
        }
        if !state.reduce_motion
            && state.music_axis
            && state.mini_mode
            && state.effective_fx == WaveformFxMode::Dynamic
        {
            return 100;
        }
        return 200;
    }
    350
}

fn should_visual_ticker_notify(state: VisualTickerState) -> bool {
    if !state.visible {
        return false;
    }
    state.loading_anim || state.cover_flow_anim || state.playing
}

fn initial_normal_size(config: &rytm_core::AppConfig) -> Size<Pixels> {
    match (
        config.window_placement.width,
        config.window_placement.height,
    ) {
        (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w >= 360.0 && h >= 112.0 => {
            size(px(w), px(h))
        }
        _ => NORMAL_SIZE,
    }
}

fn clamp_resized_window_origin(
    window: &Window,
    target_size: Size<Pixels>,
    cx: &mut Context<UltraFastApp>,
) {
    let displays: Vec<crate::RectF32> = cx
        .displays()
        .into_iter()
        .map(|d| crate::rect_from_bounds(d.visible_bounds()))
        .collect();
    let origin = window.window_bounds().get_bounds().origin;
    let desired = crate::RectF32 {
        x: f32::from(origin.x),
        y: f32::from(origin.y),
        w: f32::from(target_size.width),
        h: f32::from(target_size.height),
    };
    let Some(clamped) = crate::clamp_window_rect(
        desired,
        &displays,
        f32::from(MINI_SIZE.width),
        f32::from(MINI_SIZE.height),
    ) else {
        return;
    };
    let dx = clamped.x - desired.x;
    let dy = clamped.y - desired.y;
    if dx.abs() < 1.0 && dy.abs() < 1.0 {
        return;
    }
    #[cfg(target_os = "windows")]
    if let Some(raw) = hwnd(window) {
        use windows::Win32::{
            Foundation::{HWND, RECT},
            UI::WindowsAndMessaging::{
                GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
            },
        };
        let handle = HWND(raw as *mut _);
        let scale = window.scale_factor();
        let mut rect = RECT::default();
        // SAFETY: `handle` belongs to the application's live window on the UI thread.
        if unsafe { GetWindowRect(handle, &mut rect) }.is_ok() {
            let new_x = rect.left + (dx * scale).round() as i32;
            let new_y = rect.top + (dy * scale).round() as i32;
            let _ = unsafe {
                SetWindowPos(
                    handle,
                    None,
                    new_x,
                    new_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn hwnd(_window: &Window) -> Option<isize> {
    None
}

pub(crate) fn is_window_minimized(window: &Window) -> bool {
    if !window.is_visible() {
        return true;
    }
    #[cfg(target_os = "windows")]
    if let Some(raw) = hwnd(window) {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};
        // The platform handle belongs to this window and is evaluated on its UI thread.
        return unsafe { IsIconic(HWND(raw as *mut _)).as_bool() };
    }
    #[cfg(not(target_os = "windows"))]
    {
        let bounds = window.bounds();
        return bounds.size.width <= px(1.0) || bounds.size.height <= px(1.0);
    }
    #[cfg(target_os = "windows")]
    false
}

fn set_visible(window: &Window, visible: bool) {
    #[cfg(target_os = "windows")]
    if let Some(raw) = hwnd(window) {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
        let handle = HWND(raw as *mut _);
        // The platform handle belongs to this window and is used on its UI thread.
        unsafe {
            if visible {
                let _ = ShowWindow(
                    handle,
                    if IsIconic(handle).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_SHOW
                    },
                );
                let _ = SetForegroundWindow(handle);
            } else {
                let _ = ShowWindow(handle, SW_HIDE);
            }
        }
        return;
    }
    if visible {
        window.activate_window();
    } else {
        window.minimize_window();
    }
}

pub(crate) fn set_topmost(_window: &Window, _topmost: bool) {
    #[cfg(target_os = "windows")]
    if let Some(raw) = hwnd(_window) {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
        let order = if _topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        // The platform handle belongs to this window and is used on its UI thread.
        let result = unsafe {
            SetWindowPos(
                HWND(raw as *mut _),
                Some(order),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
        if let Err(error) = result {
            tracing::debug!(%error, "could not change mini-player z-order");
        }
    }
}

fn resolve_click_control(
    action: &Value,
    visible: &[Control],
    last_snapshot: Option<&(u64, Vec<Control>)>,
    tr: impl Fn(Text) -> &'static str,
) -> Result<Control, &'static str> {
    if let Some(raw_seq) = action.get("snapshot_seq")
        && !raw_seq.is_null()
    {
        let Some(expected_seq) = raw_seq.as_u64() else {
            return Err("Invalid snapshot_seq");
        };
        let Some((captured_seq, _)) = last_snapshot else {
            return Err("No UI snapshot captured; call snapshot first");
        };
        if expected_seq != *captured_seq {
            return Err("Stale UI snapshot; capture a new snapshot");
        }
    }
    if let Some(raw_ref) = action.get("ref").and_then(Value::as_u64) {
        let Some((_, captured)) = last_snapshot else {
            return Err("No UI snapshot captured; call snapshot first");
        };
        let Some(index) = raw_ref.checked_sub(1).and_then(|i| usize::try_from(i).ok()) else {
            return Err("Stale or invalid UI ref; capture a new snapshot");
        };
        let Some(captured_ctrl) = captured.get(index) else {
            return Err("Stale or out-of-range UI ref; capture a new snapshot");
        };
        if visible.len() != captured.len()
            && !captured[..=index].iter().enumerate().all(|(i, ctrl)| {
                visible
                    .get(i)
                    .is_some_and(|c| c.id == ctrl.id && c.action == ctrl.action)
            })
        {
            return Err("Stale UI ref; capture a new snapshot");
        }
        if !visible
            .get(index)
            .is_some_and(|c| c.id == captured_ctrl.id && c.action == captured_ctrl.action)
        {
            return Err("Stale UI ref; capture a new snapshot");
        }
        return Ok(*captured_ctrl);
    }
    if let Some(id) = action
        .get("selector")
        .and_then(Value::as_str)
        .and_then(|selector| selector.strip_prefix('#'))
        && let Some(ctrl) = visible.iter().find(|entry| entry.id == id)
    {
        return Ok(*ctrl);
    }
    if let Some(text) = action.get("text").and_then(Value::as_str)
        && let Some(ctrl) = visible
            .iter()
            .find(|entry| tr(entry.label).eq_ignore_ascii_case(text))
    {
        return Ok(*ctrl);
    }
    Err("Native control is unavailable")
}

#[cfg(test)]
mod tests {
    use super::{LruBudget, Overlay, decode_wallpaper_render_image, side_pane_width, sidebar};

    #[test]
    fn a_pane_beside_the_page_leaves_the_page_room_to_stand_on_its_own() {
        for overlay in [Overlay::Copilot, Overlay::Queue] {
            assert_eq!(side_pane_width(overlay, 1279.0), None);
            for width in 1280..=2560 {
                let width = width as f32;
                let pane = side_pane_width(overlay, width).expect("room for the pane");
                assert!(
                    width - sidebar::width_for(width) - pane >= 640.0,
                    "{width}px"
                );
            }
        }
        assert_eq!(side_pane_width(Overlay::Settings, 2560.0), None);
    }

    #[test]
    fn command_keys_respect_the_os_input_modifiers_and_do_not_toggle_on_repeat() {
        use super::{ControlAction, Overlay, command_toggle, primary_modifier};
        use gpui::Modifiers;
        let cmd = Modifiers {
            platform: true,
            ..Default::default()
        };
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        assert!(primary_modifier(cmd, true));
        assert!(!primary_modifier(cmd, false));
        for mac in [true, false] {
            assert!(primary_modifier(ctrl, mac));
            assert!(!primary_modifier(Modifiers { alt: true, ..ctrl }, mac));
            assert!(!primary_modifier(
                Modifiers {
                    platform: true,
                    ..ctrl
                },
                mac
            ));
            assert!(!primary_modifier(Modifiers::default(), mac));
        }
        for (key, shift, action) in [
            ("k", false, ControlAction::Toggle(Overlay::Palette)),
            ("j", false, ControlAction::Toggle(Overlay::Copilot)),
            ("L", true, ControlAction::ToggleTalkTranslate),
        ] {
            assert_eq!(command_toggle(key, shift, true, false), Some(action));
            assert_eq!(command_toggle(key, shift, true, true), None);
        }
        assert_eq!(command_toggle("l", true, false, false), None);
        assert_eq!(command_toggle("l", false, true, false), None);
    }

    #[test]
    fn alt_and_an_arrow_walk_the_pages_and_nothing_else_does() {
        use super::{Step, page_step};
        use gpui::Modifiers;
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let cmd = Modifiers {
            platform: true,
            ..Default::default()
        };
        for typing in [false, true] {
            assert_eq!(page_step("left", alt, typing, false), Some(Step::Back));
            assert_eq!(page_step("right", alt, typing, false), Some(Step::Forward));
            assert_eq!(page_step("[", cmd, typing, true), Some(Step::Back));
            assert_eq!(page_step("]", cmd, typing, true), Some(Step::Forward));
        }
        assert_eq!(page_step("left", alt, false, true), Some(Step::Back));
        assert_eq!(
            page_step("left", alt, true, true),
            None,
            "Option+Left moves by words in a macOS text field"
        );
        let plain = Modifiers::default();
        for (key, mods) in [
            ("left", plain),
            ("up", alt),
            ("[", cmd),
            (
                "left",
                Modifiers {
                    control: true,
                    ..alt
                },
            ),
            ("left", Modifiers { shift: true, ..alt }),
        ] {
            assert_eq!(page_step(key, mods, false, false), None, "{key} {mods:?}");
        }
    }

    #[test]
    fn timestamp_link_follows_the_playing_media_and_never_exposes_local_paths() {
        use rytm_core::{CinemaVideoMode, MediaSource, PlaybackSnapshot, Track, VideoItem};
        let mut playback = PlaybackSnapshot {
            current_track: Some(Track {
                id: "AbC-De_f123".into(),
                ..Track::default()
            }),
            ..PlaybackSnapshot::default()
        };
        assert_eq!(
            super::share_link(&playback, 83_999, None),
            Some((
                "https://music.youtube.com/watch?v=AbC-De_f123&t=83s".into(),
                83
            ))
        );
        playback.current_track.as_mut().unwrap().source = MediaSource::Local;
        assert_eq!(super::share_link(&playback, 123, None), None);
        playback.current_video = Some(
            serde_json::from_value::<VideoItem>(serde_json::json!({
                "id":"aBcD1234-__","title":"Tea","channel":"Room","duration_ms":60000,
                "thumbnail_url":"","is_short":false,"chapters":[]
            }))
            .unwrap(),
        );
        playback.video_mode = Some(CinemaVideoMode::SyncedNative);
        assert_eq!(
            super::share_link(&playback, 550, None),
            Some(("https://youtu.be/aBcD1234-__?t=0s".into(), 0))
        );
        assert_eq!(
            super::share_link(&playback, 7_100, None),
            Some(("https://youtu.be/aBcD1234-__?t=7s".into(), 7))
        );
        assert_eq!(
            super::share_link(&playback, 7_100, Some("aBcD1234-__")),
            Some(("https://youtu.be/aBcD1234-__".into(), 0))
        );
        playback.current_video.as_mut().unwrap().id = "bad&private".into();
        assert_eq!(super::share_link(&playback, 7_100, None), None);
    }

    #[test]
    fn lru_budget_evicts_by_count_and_bytes_while_protecting_active_key() {
        let mut budget = LruBudget::new(2, 100);
        budget.touch(1, 1);
        budget.set_bytes(1, 40);
        budget.touch(2, 1);
        budget.set_bytes(2, 40);
        // Refresh entry 1 so entry 2 becomes least-recently-used.
        budget.touch(1, 1);

        // Advance past the 2-frame active window so entries are evictable.
        budget.touch(3, 5);
        budget.set_bytes(3, 50);
        let evicted = budget.pop_evictions(3, 5);
        assert_eq!(evicted, vec![2]);
        assert_eq!(budget.total_bytes, 90);
        assert!(!budget.entries.contains_key(&2));

        // Increasing active entry 3 past byte budget evicts stale entry 1 while protecting 3.
        budget.set_bytes(3, 95);
        let evicted = budget.pop_evictions(3, 5);
        assert_eq!(evicted, vec![1]);
        assert_eq!(budget.total_bytes, 95);
        assert!(budget.entries.contains_key(&3));

        // Over-budget active key alone never evicts itself.
        budget.set_bytes(3, 150);
        assert!(budget.pop_evictions(3, 5).is_empty());
    }

    #[test]
    fn lru_budget_never_evicts_active_frame_entries_below_hard_limit() {
        let mut budget = LruBudget::new_with_hard(4, 400, 128, 12800);
        for key in 1..=64_u64 {
            budget.touch(key, 10);
            budget.set_bytes(key, 20);
            assert!(
                budget.pop_evictions(key, 10).is_empty(),
                "active frame entries must not evict sibling cards"
            );
        }
        assert_eq!(budget.entries.len(), 64);

        // After 3 frames pass without touching keys 1..=64, touching key 999 sweeps back to cap 4.
        budget.touch(999, 13);
        budget.set_bytes(999, 20);
        let evicted = budget.pop_evictions(999, 13);
        assert_eq!(evicted.len(), 61);
        assert_eq!(budget.entries.len(), 4);
        assert!(budget.entries.contains_key(&999));
    }

    #[test]
    fn decode_wallpaper_render_image_converts_rgba_to_bgra() {
        let img = image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 10, 20, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode png");

        let rendered = decode_wallpaper_render_image(png.get_ref()).expect("decode render image");
        assert_eq!(rendered.frame_count(), 1);
        assert_eq!(
            rendered.as_bytes(0),
            Some(&[20, 10, 255, 255, 20, 10, 255, 255][..])
        );
    }

    #[test]
    fn decode_wallpaper_render_image_downscales_oversized_images_within_4k() {
        let img = image::RgbaImage::from_pixel(4000, 2000, image::Rgba([0, 128, 255, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode oversized png");

        let rendered = decode_wallpaper_render_image(png.get_ref()).expect("decode downscaled");
        let size = rendered.size(0);
        assert!(i32::from(size.width) <= 3840);
        assert!(i32::from(size.height) <= 2160);
    }

    #[test]
    fn decode_wallpaper_render_image_rejects_above_decoded_byte_budget() {
        let img = image::RgbaImage::from_pixel(4000, 3000, image::Rgba([0, 128, 255, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode oversized png");

        assert!(decode_wallpaper_render_image(png.get_ref()).is_none());
    }

    #[test]
    fn resolve_click_control_rejects_missing_or_stale_snapshot_refs() {
        use super::{Control, ControlAction, resolve_click_control};
        use crate::{i18n::Text, icons::IconName, state::MusicView};
        use serde_json::json;

        let home = Control::new(
            "nav-home",
            Text::Home,
            IconName::House,
            ControlAction::Music(MusicView::Home),
        );
        let search = Control::new(
            "nav-search",
            Text::Search,
            IconName::Search,
            ControlAction::Music(MusicView::Search),
        );
        let visible = [home, search];

        assert!(resolve_click_control(&json!({"ref": 1}), &visible, None, |_| "Home").is_err());

        let snapshot = (1_u64, vec![home, search]);
        let resolved =
            resolve_click_control(&json!({"ref": 1}), &visible, Some(&snapshot), |_| "Home")
                .expect("matching ref");
        assert_eq!(resolved.id, "nav-home");

        let changed_visible = [search, home];
        assert!(
            resolve_click_control(
                &json!({"ref": 1}),
                &changed_visible,
                Some(&snapshot),
                |_| "Home"
            )
            .is_err()
        );
        assert!(
            resolve_click_control(&json!({"ref": 9}), &visible, Some(&snapshot), |_| "Home")
                .is_err()
        );

        // Negative or non-integer snapshot_seq is rejected rather than treated as omitted.
        assert_eq!(
            resolve_click_control(
                &json!({"ref": 1, "snapshot_seq": -1}),
                &visible,
                Some(&snapshot),
                |_| "Home"
            )
            .err(),
            Some("Invalid snapshot_seq")
        );
        assert_eq!(
            resolve_click_control(
                &json!({"ref": 1, "snapshot_seq": "1"}),
                &visible,
                Some(&snapshot),
                |_| "Home"
            )
            .err(),
            Some("Invalid snapshot_seq")
        );

        // Stale snapshot_seq is rejected; matching snapshot_seq succeeds.
        assert!(
            resolve_click_control(
                &json!({"ref": 1, "snapshot_seq": 99}),
                &visible,
                Some(&snapshot),
                |_| "Home"
            )
            .is_err()
        );
        assert_eq!(
            resolve_click_control(
                &json!({"ref": 1, "snapshot_seq": 1}),
                &visible,
                Some(&snapshot),
                |_| "Home"
            )
            .expect("matching snapshot_seq")
            .id,
            "nav-home"
        );

        // Length mismatch where an earlier prefix entry changed is rejected even if target index matches.
        let shifted_visible = [search, search];
        let longer_snapshot = (2_u64, vec![home, search, home]);
        assert!(
            resolve_click_control(
                &json!({"ref": 2, "snapshot_seq": 2}),
                &shifted_visible,
                Some(&longer_snapshot),
                |_| "Search"
            )
            .is_err()
        );
    }

    #[test]
    fn resolve_click_control_rejects_stale_ref_when_control_action_changes() {
        use super::{Control, ControlAction, resolve_click_control};
        use crate::{i18n::Text, icons::IconName};
        use serde_json::json;

        let auth_sign_in = Control::new(
            "auth",
            Text::SignIn,
            IconName::CircleUser,
            ControlAction::Auth(false),
        );
        let auth_sign_out = Control::new(
            "auth",
            Text::SwitchAccount,
            IconName::CircleUser,
            ControlAction::Auth(true),
        );
        let snapshot = (1_u64, vec![auth_sign_in]);
        let visible_after_auth = [auth_sign_out];

        assert!(
            resolve_click_control(
                &json!({"ref": 1, "snapshot_seq": 1}),
                &visible_after_auth,
                Some(&snapshot),
                |_| "Sign out",
            )
            .is_err()
        );
    }

    #[test]
    fn finite_clamped_alpha_handles_nan_and_infinity() {
        use super::finite_clamped_alpha;

        assert_eq!(finite_clamped_alpha(f32::NAN, 0.35, 1.0, 0.8), 0.8);
        assert_eq!(finite_clamped_alpha(f32::INFINITY, 0.0, 1.0, 0.5), 0.5);
        assert_eq!(finite_clamped_alpha(f32::NEG_INFINITY, 0.0, 1.0, 0.5), 0.5);
        assert_eq!(finite_clamped_alpha(0.1, 0.35, 1.0, 0.8), 0.35);
        assert_eq!(finite_clamped_alpha(1.5, 0.0, 1.0, 0.5), 1.0);
    }

    #[test]
    fn failed_artwork_entry_retries_after_ttl() {
        use super::FailedArtworkTracker;
        use std::time::{Duration, Instant};

        let mut tracker = FailedArtworkTracker::new(Duration::from_secs(30), 2);
        let t0 = Instant::now();
        tracker.record(101, t0);
        assert!(tracker.check_fresh(101, t0 + Duration::from_secs(10)));
        assert!(!tracker.check_fresh(101, t0 + Duration::from_secs(31)));
        // Second call immediately after expiry also stays false (entry was evicted on expiry).
        assert!(!tracker.check_fresh(101, t0 + Duration::from_secs(31)));

        // Capacity bound evicts the oldest recorded failure.
        tracker.record(1, t0);
        tracker.record(2, t0 + Duration::from_secs(1));
        tracker.record(3, t0 + Duration::from_secs(2));
        assert!(!tracker.check_fresh(1, t0 + Duration::from_secs(3)));
        assert!(tracker.check_fresh(2, t0 + Duration::from_secs(3)));
        assert!(tracker.check_fresh(3, t0 + Duration::from_secs(3)));
    }

    #[test]
    fn failed_artwork_observation_records_cooldown_before_eviction_and_allows_retry_after_ttl() {
        use super::{FailedArtworkTracker, LruBudget, handle_failed_artwork_key};
        use std::collections::HashMap;
        use std::time::{Duration, Instant};

        let mut items: HashMap<u64, Result<(), &'static str>> = HashMap::new();
        let mut budget = LruBudget::new_with_hard(4, 1024, 8, 2048);
        let mut failed = FailedArtworkTracker::new(Duration::from_secs(30), 8);
        let key = 42_u64;
        let t0 = Instant::now();

        // Pending decode later settles to Err: pre-check is false so the caller observes Err,
        // removes the failed slot, and arms the cooldown TTL.
        items.insert(key, Err("decode failed"));
        assert!(!failed.check_fresh(key, t0));
        assert!(items.contains_key(&key));
        handle_failed_artwork_key(&mut items, &mut budget, &mut failed, key, t0);
        assert!(!items.contains_key(&key));

        // Within TTL, cooldown blocks retries immediately.
        assert!(failed.check_fresh(key, t0 + Duration::from_secs(10)));
        // Past TTL, cooldown expires and `items` does not hold the old Err entry, allowing retry.
        assert!(!failed.check_fresh(key, t0 + Duration::from_secs(31)));
        assert!(!items.contains_key(&key));
    }

    #[test]
    fn visual_ticker_cadence_and_playhead_clock_gating() {
        use super::{VisualTickerState, should_visual_ticker_notify, visual_ticker_delay_ms};
        use rytm_core::WaveformFxMode;

        let base = VisualTickerState {
            visible: true,
            playing: false,
            cinema_active: false,
            music_axis: true,
            music_visual_surface: false,
            mini_mode: false,
            effective_fx: WaveformFxMode::Dynamic,
            visualizer_active: false,
            reduce_motion: false,
            loading_anim: false,
            cover_flow_anim: false,
        };

        // Paused or stopped on visible Music Stage with Dynamic FX -> idle delay, ZERO repaints.
        let paused_stage = VisualTickerState {
            music_visual_surface: true,
            visualizer_active: true,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(paused_stage), 350);
        assert!(!should_visual_ticker_notify(paused_stage));

        // Hidden or minimized window while playing -> idle delay, ZERO repaints.
        let hidden_playing = VisualTickerState {
            visible: false,
            playing: true,
            music_visual_surface: true,
            visualizer_active: true,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(hidden_playing), 350);
        assert!(!should_visual_ticker_notify(hidden_playing));

        // Home/Library while playing with Dynamic FX -> lightweight 200ms cadence (never 16ms root starvation).
        let playing_home = VisualTickerState {
            playing: true,
            music_visual_surface: false,
            mini_mode: false,
            effective_fx: WaveformFxMode::Dynamic,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(playing_home), 200);
        assert!(should_visual_ticker_notify(playing_home));

        // Mini player while playing with Dynamic FX -> lightweight 100ms cadence (never 16ms).
        let playing_mini_dynamic = VisualTickerState {
            playing: true,
            music_visual_surface: false,
            mini_mode: true,
            effective_fx: WaveformFxMode::Dynamic,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(playing_mini_dynamic), 100);
        assert!(should_visual_ticker_notify(playing_mini_dynamic));

        // Stage/EQ while playing with Dynamic FX -> 16ms high-rate visual tick.
        let playing_stage = VisualTickerState {
            playing: true,
            music_visual_surface: true,
            effective_fx: WaveformFxMode::Dynamic,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(playing_stage), 16);
        assert!(should_visual_ticker_notify(playing_stage));

        // Playing with WaveformFxMode::Off -> 200ms clock tick still notifies so dock playhead advances.
        let playing_fx_off = VisualTickerState {
            playing: true,
            music_visual_surface: true,
            effective_fx: WaveformFxMode::Off,
            visualizer_active: false,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(playing_fx_off), 200);
        assert!(should_visual_ticker_notify(playing_fx_off));

        // Playing with reduce_motion == true on Stage -> 200ms clock tick still notifies so dock playhead advances.
        let playing_reduced_motion = VisualTickerState {
            playing: true,
            music_visual_surface: true,
            effective_fx: WaveformFxMode::Off,
            visualizer_active: true,
            reduce_motion: true,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(playing_reduced_motion), 200);
        assert!(should_visual_ticker_notify(playing_reduced_motion));

        // Playing YouTube audio outside Cinema -> 200ms clock tick still notifies so dock playhead advances.
        let playing_youtube_home = VisualTickerState {
            playing: true,
            music_axis: false,
            music_visual_surface: false,
            cinema_active: false,
            effective_fx: WaveformFxMode::Off,
            ..base
        };
        assert_eq!(visual_ticker_delay_ms(playing_youtube_home), 200);
        assert!(should_visual_ticker_notify(playing_youtube_home));
    }

    #[test]
    fn next_window_placement_rounds_rejects_degenerate_bounds_and_skips_unchanged_saves() {
        use super::next_window_placement;
        use crate::RectF32;
        use rytm_core::WindowPlacementConfig;

        let initial = WindowPlacementConfig::default();
        assert!(
            next_window_placement(
                &initial,
                RectF32 {
                    x: 99.0,
                    y: 40.0,
                    w: 99.9,
                    h: 500.0
                },
                false,
                false,
            )
            .is_none()
        );
        assert!(
            next_window_placement(
                &initial,
                RectF32 {
                    x: f32::NAN,
                    y: 40.0,
                    w: 1280.0,
                    h: 820.0
                },
                false,
                false,
            )
            .is_none()
        );

        let normal = next_window_placement(
            &initial,
            RectF32 {
                x: 120.4,
                y: 80.6,
                w: 1280.2,
                h: 819.8,
            },
            false,
            false,
        )
        .expect("normal placement");
        assert_eq!(
            (
                normal.x,
                normal.y,
                normal.width,
                normal.height,
                normal.maximized
            ),
            (Some(120.0), Some(81.0), Some(1280.0), Some(820.0), false)
        );
        assert!(
            next_window_placement(
                &normal,
                RectF32 {
                    x: 120.1,
                    y: 80.9,
                    w: 1280.4,
                    h: 819.6
                },
                false,
                false,
            )
            .is_none()
        );

        let mini = next_window_placement(
            &normal,
            RectF32 {
                x: 32.7,
                y: 64.2,
                w: 360.0,
                h: 112.0,
            },
            false,
            true,
        )
        .expect("mini placement");
        assert_eq!((mini.mini_x, mini.mini_y), (Some(33.0), Some(64.0)));
        assert_eq!((mini.width, mini.height), (Some(1280.0), Some(820.0)));
    }

    #[test]
    fn btree_indexed_lru_failed_tracker_and_rejected_oversize_evict_oldest_first() {
        use super::{FailedArtworkTracker, LruBudget, record_rejected_oversize};
        use std::collections::{HashSet, VecDeque};
        use std::time::{Duration, Instant};

        let mut budget = LruBudget::new_with_hard(2, 200, 3, 300);
        for key in [10_u64, 20, 30, 40] {
            budget.touch(key, 1);
            budget.set_bytes(key, 10);
        }
        budget.touch(10, 1);
        budget.touch(20, 1);
        // Active-frame count 4 exceeds hard_max_entries 3; oldest entry (30) is evicted first.
        assert_eq!(budget.pop_evictions(20, 1), vec![30]);
        assert_eq!(budget.entries.len(), budget.order.len());

        // Advancing past 2 frames evicts remaining stale entries in exact oldest-first order (40, then 10).
        budget.touch(50, 5);
        budget.set_bytes(50, 10);
        assert_eq!(budget.pop_evictions(50, 5), vec![40, 10]);
        assert!(budget.entries.contains_key(&20));
        assert!(budget.entries.contains_key(&50));
        assert_eq!(budget.entries.len(), budget.order.len());

        budget.remove(20);
        assert_eq!(budget.entries.len(), 1);
        assert_eq!(budget.order.len(), 1);
        budget.clear();
        assert!(budget.entries.is_empty() && budget.order.is_empty());

        let t0 = Instant::now();
        let mut failed = FailedArtworkTracker::new(Duration::from_secs(30), 3);
        failed.record(100, t0);
        failed.record(200, t0 + Duration::from_secs(1));
        failed.record(300, t0 + Duration::from_secs(2));
        // Re-recording 100 refreshes its sequence position so 200 becomes oldest.
        failed.record(100, t0 + Duration::from_secs(3));
        failed.record(400, t0 + Duration::from_secs(4));
        assert!(!failed.check_fresh(200, t0 + Duration::from_secs(5)));
        assert!(failed.check_fresh(300, t0 + Duration::from_secs(5)));
        assert!(failed.check_fresh(100, t0 + Duration::from_secs(5)));
        assert!(failed.check_fresh(400, t0 + Duration::from_secs(5)));
        assert_eq!(failed.entries.len(), failed.order.len());

        assert!(!failed.check_fresh(300, t0 + Duration::from_secs(33)));
        assert_eq!(failed.entries.len(), failed.order.len());
        failed.clear();
        assert!(failed.entries.is_empty() && failed.order.is_empty());

        let mut rejected = (VecDeque::new(), HashSet::new());
        record_rejected_oversize(&mut rejected, 1, 3);
        record_rejected_oversize(&mut rejected, 2, 3);
        record_rejected_oversize(&mut rejected, 3, 3);
        record_rejected_oversize(&mut rejected, 1, 3);
        assert_eq!(rejected.0.len(), 3);
        assert_eq!(rejected.1.len(), 3);

        record_rejected_oversize(&mut rejected, 4, 3);
        assert!(!rejected.1.contains(&1));
        assert!(rejected.1.contains(&2));
        assert!(rejected.1.contains(&3));
        assert!(rejected.1.contains(&4));
        assert_eq!(rejected.0.len(), rejected.1.len());
    }
}
