use std::f32::consts::{FRAC_PI_2, PI};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, BoxShadow, Context, FontWeight, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, Pixels, Point, StatefulInteractiveElement, Styled,
    StyledText, Window, canvas, div, fill, linear_color_stop, linear_gradient, point, px, rgb,
    size,
};
use rytm_core::{LyricLine, WaveformFxMode, WaveformSectionKind};

use crate::{app::UltraFastApp, theme::RytmThemePalette};

use super::stage::{
    StageChoreography, build_kinetic_line_sweep_highlight_runs_with_vocal,
    build_kinetic_word_highlight_runs_with_vocal, grapheme_unit_ranges, line_sweep_progress,
    lyric_seek_ms, seek_stage_to, tabular_nums,
};

/// Every font size the Kinetic stage may request. GPUI keeps each rasterized glyph size in its
/// atlas until the scale factor changes, so sizes only ever come from this list: `[..9]` serves
/// every stage, `[9..12]` opens on large focus stages, and the last two are the watermark.
pub(super) const FONT_LADDER_PX: [f32; 14] = [
    11.0, 13.0, 18.0, 22.0, 30.0, 40.0, 52.0, 64.0, 78.0, 96.0, 120.0, 144.0, 180.0, 220.0,
];

const LYRIC_LADDER_COUNT: usize = 9;
const DISPLAY_LADDER_END: usize = 12;
const HERO_LADDER: &[f32] = slice_ladder(3, DISPLAY_LADDER_END);
const LEAD_LADDER: &[f32] = slice_ladder(1, LYRIC_LADDER_COUNT);
const CUT_ANIM_DURATION_S: f32 = 0.28;
const SNAP_ECHO_DURATION_S: f32 = 0.16;
const LEAD_RATIO: f32 = 0.45;
const TATEGAKI_COLUMN_SHARE: f32 = 0.62;
const TATEGAKI_CELL_STRIDE: f32 = 1.08;
const TATEGAKI_CELL_W_EM: f32 = 1.15;

const fn slice_ladder(start: usize, end: usize) -> &'static [f32] {
    FONT_LADDER_PX.split_at(end).0.split_at(start).1
}

/// Stage size class. Rung 0 holds the docked lyric column (never wider than 720px), stacked
/// layouts, and focus windows under 1280x814, and keeps the original 78px ceiling; each larger
/// focus stage unlocks one display step plus roomier context lines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PvStageRung {
    pub hero_cap_px: f32,
    pub context_font_px: f32,
    pub stack_gap_px: f32,
}

const STAGE_RUNGS: [PvStageRung; 4] = [
    PvStageRung {
        hero_cap_px: 78.0,
        context_font_px: 13.0,
        stack_gap_px: 14.0,
    },
    PvStageRung {
        hero_cap_px: 96.0,
        context_font_px: 18.0,
        stack_gap_px: 24.0,
    },
    PvStageRung {
        hero_cap_px: 120.0,
        context_font_px: 18.0,
        stack_gap_px: 30.0,
    },
    PvStageRung {
        hero_cap_px: 144.0,
        context_font_px: 22.0,
        stack_gap_px: 36.0,
    },
];

impl PvStageRung {
    fn for_stage(stage_w: f32, stage_h: f32) -> Self {
        STAGE_RUNGS
            .into_iter()
            .rev()
            .find(|rung| rung.hero_cap_px <= stage_h * 0.118 && rung.hero_cap_px <= stage_w * 0.075)
            .unwrap_or(STAGE_RUNGS[0])
    }

    /// Multiplier for the compact stage's fixed widths and decor extents; exactly 1.0 on rung 0.
    fn k(self) -> f32 {
        self.hero_cap_px / STAGE_RUNGS[0].hero_cap_px
    }

    fn measure_px(self, stage_w: f32) -> f32 {
        (stage_w * 0.78).clamp(260.0, 920.0 * self.k())
    }

    fn width_scale(self, stage_w: f32) -> f32 {
        (stage_w / 900.0).clamp(0.75, 1.25 * self.k())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PvLayoutKind {
    Stamp,
    Tategaki,
    EditorialSplit,
    BracketStage,
    DiagonalCut,
    TypeWipe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PvDecorKind {
    Brackets,
    ArcRing,
    DiagonalSlash,
    StarSparks,
    HorizonWave,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct PvCutPlan {
    pub layout: PvLayoutKind,
    pub decor: PvDecorKind,
    pub watermark: Option<String>,
    pub hero_font_px: f32,
    pub hero_line_h_px: f32,
    pub lead_font_px: f32,
    pub secondary_font_px: f32,
    pub watermark_font_px: f32,
    pub is_japanese: bool,
    pub unit_count: usize,
    pub stage: PvStageRung,
    /// Widest a horizontal lyric row may run before it wraps.
    pub measure_px: f32,
}

impl PvCutPlan {
    fn em(&self) -> f32 {
        cut_em(self.hero_font_px)
    }

    pub(super) fn tategaki_side_max_w(&self) -> f32 {
        tategaki_side_room(self.measure_px, self.hero_font_px)
    }
}

/// Multiplier for gaps, paddings, and slide offsets inside a cut; exactly 1.0 up to 78px.
fn cut_em(hero_font_px: f32) -> f32 {
    (hero_font_px / STAGE_RUNGS[0].hero_cap_px).max(1.0)
}

fn spaced(base_px: f32, em: f32) -> f32 {
    (base_px * em).round()
}

/// Room for the horizontal latter half beside a tategaki column, its rule, and their gaps.
fn tategaki_side_room(measure_px: f32, hero_font_px: f32) -> f32 {
    let gap = spaced(16.0, cut_em(hero_font_px));
    (measure_px - hero_font_px * TATEGAKI_CELL_W_EM - 2.0 * gap - 2.0).max(120.0)
}

pub(super) struct JizuraStageInput<'a> {
    pub track_id: Option<&'a str>,
    pub track_title: Option<&'a str>,
    pub track_artist: Option<&'a str>,
    pub active_index: Option<usize>,
    pub active_line: Option<&'a LyricLine>,
    pub prev_line: Option<&'a LyricLine>,
    pub next_line: Option<&'a LyricLine>,
    pub next_raw_time_ms: Option<u64>,
    pub clock_ms: u64,
    pub offset_ms: i64,
    pub elapsed_s: f32,
    pub choreo: StageChoreography,
    pub bpm: Option<f32>,
    pub section_kind: Option<WaveformSectionKind>,
    pub is_climax: bool,
    pub cut_energy: f32,
    pub cut_section_kind: Option<WaveformSectionKind>,
    pub cut_is_climax: bool,
    pub spectrum_smooth: &'a [f32; 64],
    pub stage_w: f32,
    pub stage_h: f32,
    pub user_scale: f32,
    pub is_playing: bool,
    pub reduce_motion: bool,
    pub full_bleed: bool,
    pub palette: RytmThemePalette,
    pub primary: Hsla,
    pub secondary: Hsla,
    pub luminous: Hsla,
    pub interlude_label: &'a str,
}

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Snappy exponential ease-out (`0 -> 1` in ~220-300ms).
pub(super) fn out_expo(t: f32) -> f32 {
    let t = sanitize_unit(t);
    if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        1.0 - 2.0_f32.powf(-10.0 * t)
    }
}

/// Crisp exponential ease-in-out for wipe cursors and sliding masks.
pub(super) fn in_out_expo(t: f32) -> f32 {
    let t = sanitize_unit(t);
    if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else if t < 0.5 {
        0.5 * 2.0_f32.powf(20.0 * t - 10.0)
    } else {
        1.0 - 0.5 * 2.0_f32.powf(-20.0 * t + 10.0)
    }
}

/// Slight overshoot settle for geometric sparks and sticker stamps.
pub(super) fn out_back(t: f32, s: f32) -> f32 {
    let t = sanitize_unit(t);
    if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        let s = if s.is_finite() { s } else { 1.70158 };
        let u = t - 1.0;
        1.0 + (s + 1.0) * u * u * u + s * u * u
    }
}

/// Quartic ease-out for horizontal slice entries.
pub(super) fn out_quart(t: f32) -> f32 {
    let t = sanitize_unit(t);
    1.0 - (1.0 - t).powi(4)
}

/// Quantize lyric font sizes to the fixed 9-step ladder (`11..=78px`),
/// preventing per-frame GPUI glyph-atlas churn.
pub(super) fn quantize_font_px(px: f32) -> f32 {
    if !px.is_finite() {
        return 30.0;
    }
    let clamped = px.clamp(FONT_LADDER_PX[0], FONT_LADDER_PX[LYRIC_LADDER_COUNT - 1]);
    let mut best = FONT_LADDER_PX[0];
    let mut best_dist = (best - clamped).abs();
    for &bucket in &FONT_LADDER_PX[1..LYRIC_LADDER_COUNT] {
        let dist = (bucket - clamped).abs();
        if dist < best_dist {
            best = bucket;
            best_dist = dist;
        }
    }
    best
}

pub(super) fn watermark_font_px(stage_w: f32) -> f32 {
    if stage_w >= 1100.0 {
        FONT_LADDER_PX[13]
    } else {
        FONT_LADDER_PX[12]
    }
}

/// The step of `ladder` nearest `target` among those no larger than `limit`, or the first step
/// when none fits, so a fitted size never rounds up past the room it was fitted to.
fn ladder_step(target: f32, limit: f32, ladder: &[f32]) -> f32 {
    let target = if target.is_finite() { target } else { 30.0 };
    ladder
        .iter()
        .copied()
        .filter(|&step| step <= limit)
        .min_by(|a, b| (a - target).abs().total_cmp(&(b - target).abs()))
        .unwrap_or(ladder[0])
}

fn is_cjk_kanji(ch: char) -> bool {
    matches!(
        ch,
        '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}'
    )
}

fn is_japanese_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
            | '\u{31F0}'..='\u{31FF}'
            | '\u{FF65}'..='\u{FF9F}'
    ) || is_cjk_kanji(ch)
}

pub(super) fn is_japanese_line(text: &str) -> bool {
    text.chars().any(is_japanese_char)
}

/// Advance of one grapheme in em for the bold Japanese UI faces the stage renders with,
/// measured on Yu Gothic UI Bold and Meiryo Bold and rounded up so a fitted row stays on one line.
fn unit_advance_em(unit: &str) -> f32 {
    let Some(ch) = unit.chars().next() else {
        return 0.0;
    };
    match ch {
        '\u{1F000}'..='\u{1FAFF}' | '\u{2600}'..='\u{27BF}' => 1.25,
        '\u{FF61}'..='\u{FF9F}' => 0.5,
        '\u{1100}'..='\u{115F}'
        | '\u{2E80}'..='\u{A4CF}'
        | '\u{AC00}'..='\u{D7A3}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FE30}'..='\u{FE4F}'
        | '\u{FF00}'..='\u{FF60}'
        | '\u{FFE0}'..='\u{FFE6}'
        | '\u{20000}'..='\u{3FFFD}'
        | '—'
        | '―'
        | '…' => 1.0,
        'A'..='Z' => 0.74,
        '0'..='9' => 0.68,
        'a'..='z' => 0.62,
        _ if ch.is_ascii_punctuation() => 0.5,
        _ if ch.is_whitespace() => 0.34,
        _ => 0.7,
    }
}

fn row_advance_em(row: &str) -> f32 {
    grapheme_unit_ranges(row)
        .into_iter()
        .map(|range| unit_advance_em(&row[range]))
        .sum()
}

fn is_editorial_punct(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || matches!(
            ch,
            '、' | '。'
                | '・'
                | '／'
                | '！'
                | '？'
                | '—'
                | '―'
                | '…'
                | '「'
                | '」'
                | '『'
                | '』'
                | '（'
                | '）'
                | '【'
                | '】'
                | '〜'
                | '～'
                | '♪'
                | '♫'
                | '★'
                | '☆'
                | '　'
        )
}

fn is_content_unit(unit: &str) -> bool {
    let Some(ch) = unit.chars().next() else {
        return false;
    };
    !ch.is_whitespace() && !is_editorial_punct(ch)
}

/// Group base characters with trailing combining marks, voiced marks, and ZWJ chains.
pub(super) fn split_editorial_units(text: &str) -> Vec<&str> {
    grapheme_unit_ranges(text)
        .into_iter()
        .map(|range| &text[range])
        .collect()
}

/// Pick one signature Kanji (preferred) or leading content grapheme for the backdrop watermark.
pub(super) fn extract_watermark_char(text: &str) -> Option<String> {
    let units = split_editorial_units(text);
    if let Some(kanji) = units
        .iter()
        .copied()
        .find(|u| u.chars().next().is_some_and(is_cjk_kanji))
    {
        return Some(kanji.to_owned());
    }
    units
        .into_iter()
        .find(|u| is_content_unit(u))
        .map(str::to_owned)
}

fn trim_bounds(text: &str) -> (usize, usize) {
    let mut start = 0;
    for (idx, ch) in text.char_indices() {
        if !ch.is_whitespace() {
            start = idx;
            break;
        }
        start = text.len();
    }
    let mut end = start;
    for (idx, ch) in text.char_indices().rev() {
        if idx < start {
            break;
        }
        if !ch.is_whitespace() {
            end = idx + ch.len_utf8();
            break;
        }
    }
    (start, end)
}

fn trim_subslice(text: &str) -> &str {
    let (s, e) = trim_bounds(text);
    &text[s..e]
}

fn non_ws_units(text: &str) -> usize {
    split_editorial_units(text)
        .into_iter()
        .filter(|u| !u.chars().all(char::is_whitespace))
        .count()
}

fn is_particle_char(ch: char) -> bool {
    matches!(
        ch,
        'は' | 'が' | 'を' | 'に' | 'で' | 'と' | 'の' | 'へ' | 'も'
    )
}

/// Split a lyric line at a natural punctuation, whitespace, script-transition, or particle boundary.
pub(super) fn split_pv_phrases(text: &str) -> (&str, Option<&str>) {
    let (a, b) = pv_phrase_ranges(text);
    (&text[a], b.map(|range| &text[range]))
}

fn pv_phrase_ranges(text: &str) -> (std::ops::Range<usize>, Option<std::ops::Range<usize>>) {
    let (start, end) = trim_bounds(text);
    let trimmed = &text[start..end];
    let unit_ranges = grapheme_unit_ranges(trimmed);
    let total_units = unit_ranges.len();
    if total_units <= 5 {
        return (start..end, None);
    }

    let mid = total_units as f32 * 0.5;
    let mut best_tier1: Option<(f32, usize, usize)> = None;
    let mut best_tier2: Option<(f32, usize, usize)> = None;
    let mut best_tier3: Option<(f32, usize, usize)> = None;
    let mut best_tier4: Option<(f32, usize, usize)> = None;

    let consider = |slot: &mut Option<(f32, usize, usize)>,
                    unit_pos: usize,
                    left_end: usize,
                    right_start: usize,
                    min_units: usize| {
        if left_end == 0 || right_start >= trimmed.len() || left_end > right_start {
            return;
        }
        let left = trim_subslice(&trimmed[..left_end]);
        let right = trim_subslice(&trimmed[right_start..]);
        if non_ws_units(left) < min_units || non_ws_units(right) < min_units {
            return;
        }
        let dist = (unit_pos as f32 - mid).abs();
        if slot.is_none_or(|(best_d, _, _)| dist < best_d) {
            *slot = Some((dist, left_end, right_start));
        }
    };

    for (idx, range) in unit_ranges.iter().enumerate() {
        let unit = &trimmed[range.clone()];
        let Some(ch) = unit.chars().next() else {
            continue;
        };
        if matches!(ch, '・' | '/' | '／' | '—') {
            consider(&mut best_tier1, idx, range.start, range.end, 2);
        } else if matches!(ch, '、' | '。' | '!' | '！' | '?' | '？' | ',' | ';' | '…') {
            consider(&mut best_tier1, idx + 1, range.end, range.end, 2);
        } else if ch.is_whitespace() {
            consider(&mut best_tier2, idx, range.start, range.end, 2);
        } else if idx > 0 {
            let prev_unit = &trimmed[unit_ranges[idx - 1].clone()];
            if let Some(prev_ch) = prev_unit.chars().next() {
                let transition = (is_japanese_char(prev_ch) && ch.is_ascii_alphanumeric())
                    || (prev_ch.is_ascii_alphanumeric() && is_japanese_char(ch));
                if transition {
                    consider(&mut best_tier3, idx, range.start, range.start, 2);
                }
            }
        }
    }

    if total_units >= 10 {
        for idx in 1..unit_ranges.len().saturating_sub(1) {
            let unit = &trimmed[unit_ranges[idx].clone()];
            if unit.chars().count() == 1
                && let Some(ch) = unit.chars().next()
                && is_particle_char(ch)
                && is_content_unit(&trimmed[unit_ranges[idx - 1].clone()])
                && is_content_unit(&trimmed[unit_ranges[idx + 1].clone()])
            {
                let end = unit_ranges[idx].end;
                consider(&mut best_tier4, idx + 1, end, end, 3);
            }
        }
    }

    let picked = best_tier1
        .or(best_tier2)
        .or(best_tier3)
        .or(best_tier4)
        .map(|(_, l, r)| (trim_subslice(&trimmed[..l]), trim_subslice(&trimmed[r..])))
        .filter(|(l, r)| !l.is_empty() && !r.is_empty());

    match picked {
        Some((l, r)) => (start..start + l.len(), Some(end - r.len()..end)),
        None => (start..end, None),
    }
}

/// Identify grammatical Japanese particles (`はがをにでとのへも`) flanked by content chars.
pub(super) fn find_japanese_particle_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let ranges = grapheme_unit_ranges(text);
    if ranges.len() < 3 {
        return Vec::new();
    }
    let mut particles = Vec::new();
    for idx in 1..ranges.len() - 1 {
        let range = &ranges[idx];
        let unit = &text[range.clone()];
        let mut chars = unit.chars();
        let Some(ch) = chars.next() else {
            continue;
        };
        if chars.next().is_some() || !is_particle_char(ch) {
            continue;
        }
        if is_content_unit(&text[ranges[idx - 1].clone()])
            && is_content_unit(&text[ranges[idx + 1].clone()])
        {
            particles.push(range.clone());
        }
    }
    particles
}

/// Attenuate particle runs to ~0.78 luminance and medium weight while preserving UTF-8 boundaries.
pub(super) fn apply_particle_attenuation(
    base_runs: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    particle_ranges: &[std::ops::Range<usize>],
    particle_luma_scale: f32,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    if particle_ranges.is_empty() || base_runs.is_empty() {
        return base_runs;
    }
    let scale = if particle_luma_scale.is_finite() {
        particle_luma_scale.clamp(0.45, 1.0)
    } else {
        0.78
    };
    let mut out = Vec::with_capacity(base_runs.len() + particle_ranges.len() * 2);
    let mut p_idx = 0usize;

    for (run_range, style) in base_runs {
        let mut cursor = run_range.start;
        while p_idx < particle_ranges.len() && particle_ranges[p_idx].end <= cursor {
            p_idx += 1;
        }
        let mut k = p_idx;
        while k < particle_ranges.len() && particle_ranges[k].start < run_range.end {
            let p_range = &particle_ranges[k];
            let seg_start = p_range.start.max(cursor);
            let seg_end = p_range.end.min(run_range.end);
            if cursor < seg_start {
                out.push((cursor..seg_start, style));
            }
            if seg_start < seg_end {
                let mut p_style = style;
                if let Some(mut color) = p_style.color {
                    color.a = (color.a * scale).clamp(0.0, 1.0);
                    p_style.color = Some(color);
                }
                p_style.font_weight = Some(FontWeight::MEDIUM);
                out.push((seg_start..seg_end, p_style));
                cursor = seg_end;
            }
            if p_range.end <= run_range.end {
                k += 1;
            } else {
                break;
            }
        }
        if cursor < run_range.end {
            out.push((cursor..run_range.end, style));
        }
    }
    out
}

fn slice_highlight_runs(
    runs: &[(std::ops::Range<usize>, HighlightStyle)],
    slice_start: usize,
    slice_end: usize,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    if slice_start >= slice_end {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (range, style) in runs {
        let s = range.start.max(slice_start);
        let e = range.end.min(slice_end);
        if s < e {
            out.push(((s - slice_start)..(e - slice_start), *style));
        }
    }
    out
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn mix_cut_seed(track_seed: u64, line_index: usize) -> u64 {
    let mut x = track_seed ^ (line_index as u64).wrapping_mul(0x9e3779b97f4a7c15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_cut_plan(
    track_seed: u64,
    line_index: usize,
    text: &str,
    section_kind: Option<WaveformSectionKind>,
    energy: f32,
    is_climax: bool,
    stage_w: f32,
    stage_h: f32,
    user_scale: f32,
) -> PvCutPlan {
    let stage_w = if stage_w.is_finite() { stage_w } else { 0.0 };
    let stage_h = if stage_h.is_finite() { stage_h } else { 0.0 };
    let user_scale = if user_scale.is_finite() {
        user_scale.clamp(0.75, 1.75)
    } else {
        1.0
    };
    let line = trim_subslice(text);
    let is_japanese = is_japanese_line(line);
    let unit_count = non_ws_units(line).max(1);
    let (phrase_a, phrase_b) = split_pv_phrases(line);
    let column = if phrase_b.is_some() { phrase_a } else { line };

    let seed = mix_cut_seed(track_seed, line_index);
    let tategaki_ok = is_japanese
        && (3..=14).contains(&unit_count)
        && stage_h >= 380.0
        && tategaki_column_room(column, stage_h) >= HERO_LADDER[0];
    let is_drop = section_kind == Some(WaveformSectionKind::Drop);
    let energy = sanitize_unit(energy);
    let stamp_ok = is_drop || (is_climax && unit_count <= 14) || unit_count <= 12;

    let mut pool = [PvLayoutKind::EditorialSplit; 8];
    let mut len = 0usize;
    let mut push = |kind: PvLayoutKind| {
        if len < pool.len() {
            pool[len] = kind;
            len += 1;
        }
    };

    if is_drop && stamp_ok {
        push(PvLayoutKind::Stamp);
        push(PvLayoutKind::Stamp);
        push(PvLayoutKind::DiagonalCut);
        push(PvLayoutKind::TypeWipe);
        if tategaki_ok {
            push(PvLayoutKind::Tategaki);
        }
    } else if is_climax && energy >= 0.70 {
        if stamp_ok {
            push(PvLayoutKind::Stamp);
        }
        push(PvLayoutKind::DiagonalCut);
        push(PvLayoutKind::EditorialSplit);
        push(PvLayoutKind::BracketStage);
        push(PvLayoutKind::TypeWipe);
        if tategaki_ok {
            push(PvLayoutKind::Tategaki);
        }
    } else {
        push(PvLayoutKind::EditorialSplit);
        push(PvLayoutKind::BracketStage);
        push(PvLayoutKind::DiagonalCut);
        push(PvLayoutKind::TypeWipe);
        if tategaki_ok {
            push(PvLayoutKind::Tategaki);
            push(PvLayoutKind::Tategaki);
        }
        if stamp_ok && (energy >= 0.55 || unit_count <= 8) {
            push(PvLayoutKind::Stamp);
        }
    }

    let layout = pool[(seed as usize) % len.max(1)];
    let decor = select_pv_decor(layout, section_kind, seed >> 8);

    let stage = PvStageRung::for_stage(stage_w, stage_h);
    let measure_px = stage.measure_px(stage_w);
    let rows = CutRows::for_layout(layout, line, phrase_a, phrase_b);
    let hero_font_px = fit_hero_font_px(
        layout, &rows, stage, stage_w, stage_h, measure_px, user_scale,
    );
    let hero_line_h_px = match layout {
        PvLayoutKind::Tategaki => hero_font_px * 1.06,
        _ => hero_font_px * 1.18,
    };
    let lead_room_px = if layout == PvLayoutKind::Tategaki {
        tategaki_side_room(measure_px, hero_font_px)
    } else {
        measure_px
    };
    let lead_font_px = fit_lead_font_px(hero_font_px, rows.lead, lead_room_px);
    let secondary_font_px = quantize_font_px((hero_font_px * 0.34).max(13.0));
    let watermark_font_px = watermark_font_px(stage_w);
    let watermark = extract_watermark_char(line);

    PvCutPlan {
        layout,
        decor,
        watermark,
        hero_font_px,
        hero_line_h_px,
        lead_font_px,
        secondary_font_px,
        watermark_font_px,
        is_japanese,
        unit_count,
        stage,
        measure_px,
    }
}

/// Rows a layout sets at hero size, plus its lead row (the tategaki latter half sits there).
struct CutRows<'a> {
    hero: [&'a str; 2],
    lead: Option<&'a str>,
}

impl<'a> CutRows<'a> {
    fn for_layout(
        layout: PvLayoutKind,
        line: &'a str,
        phrase_a: &'a str,
        phrase_b: Option<&'a str>,
    ) -> Self {
        let (hero, lead) = match (layout, phrase_b) {
            (PvLayoutKind::Stamp | PvLayoutKind::EditorialSplit, Some(b)) => {
                ([b, ""], Some(phrase_a))
            }
            (PvLayoutKind::Tategaki, Some(b)) => ([phrase_a, ""], Some(b)),
            (PvLayoutKind::DiagonalCut, Some(b)) => ([phrase_a, b], None),
            (PvLayoutKind::DiagonalCut, None) => match diagonal_split_at(line) {
                Some(mid) => ([&line[..mid], &line[mid..]], None),
                None => ([line, ""], None),
            },
            _ => ([line, ""], None),
        };
        Self { hero, lead }
    }
}

/// Byte offset splitting an unphrased line into the two diagonal rows, once it has 4+ units.
fn diagonal_split_at(text: &str) -> Option<usize> {
    let units = grapheme_unit_ranges(text);
    (units.len() >= 4).then(|| units[units.len() / 2].start)
}

/// Largest font at which `column` stands as one tategaki column inside the stage's vertical share.
fn tategaki_column_room(column: &str, stage_h: f32) -> f32 {
    let cells = split_editorial_units(column).len().max(1);
    stage_h * TATEGAKI_COLUMN_SHARE / (cells as f32 * TATEGAKI_CELL_STRIDE)
}

/// Sizes the hero from the rows it actually sets: a shorter row reads larger, the stage widens
/// the scale up to its rung's cap, and the widest row stays on one line inside the measure. A row
/// too long for that at the hero floor gets the floor and wraps.
fn fit_hero_font_px(
    layout: PvLayoutKind,
    rows: &CutRows<'_>,
    stage: PvStageRung,
    stage_w: f32,
    stage_h: f32,
    measure_px: f32,
    user_scale: f32,
) -> f32 {
    // Full-width cells are 1em, so this is the CJK unit count and a fair length for Latin rows.
    let widest_em = rows
        .hero
        .iter()
        .map(|row| row_advance_em(row))
        .fold(0.0_f32, f32::max);
    let density_px = match widest_em.ceil() as usize {
        0..=6 => 64.0,
        7..=10 => 52.0,
        11..=16 => 40.0,
        17..=24 => 30.0,
        _ => 22.0,
    };
    let layout_boost = match layout {
        PvLayoutKind::Stamp if widest_em <= 10.0 => 1.15,
        PvLayoutKind::Tategaki => 0.96,
        _ => 1.0,
    };
    let target = density_px * stage.width_scale(stage_w) * user_scale * layout_boost;
    // Horizontal padding the stamp plate and the bracket stage take out of the measure.
    let inset_px = match layout {
        PvLayoutKind::Stamp => 36.0,
        PvLayoutKind::BracketStage => 48.0,
        _ => 0.0,
    } * stage.k();
    let room = match layout {
        PvLayoutKind::Tategaki => tategaki_column_room(rows.hero[0], stage_h),
        _ => ((measure_px - inset_px) * 0.96 / widest_em.max(0.5)).max(HERO_LADDER[0]),
    };
    ladder_step(target, room.min(stage.hero_cap_px), HERO_LADDER)
}

fn fit_lead_font_px(hero_font_px: f32, lead_row: Option<&str>, room_px: f32) -> f32 {
    let limit = lead_row.map_or(f32::INFINITY, |row| {
        room_px * 0.96 / row_advance_em(row).max(0.5)
    });
    ladder_step(hero_font_px * LEAD_RATIO, limit, LEAD_LADDER)
}

fn select_pv_decor(
    layout: PvLayoutKind,
    section_kind: Option<WaveformSectionKind>,
    seed: u64,
) -> PvDecorKind {
    match layout {
        PvLayoutKind::BracketStage => return PvDecorKind::Brackets,
        PvLayoutKind::DiagonalCut => return PvDecorKind::DiagonalSlash,
        _ => {}
    }
    match section_kind {
        Some(WaveformSectionKind::Drop) => {
            const DROP_DECORS: [PvDecorKind; 4] = [
                PvDecorKind::StarSparks,
                PvDecorKind::DiagonalSlash,
                PvDecorKind::ArcRing,
                PvDecorKind::HorizonWave,
            ];
            DROP_DECORS[(seed as usize) % DROP_DECORS.len()]
        }
        Some(WaveformSectionKind::Chorus) => {
            const CHORUS_DECORS: [PvDecorKind; 5] = [
                PvDecorKind::ArcRing,
                PvDecorKind::StarSparks,
                PvDecorKind::HorizonWave,
                PvDecorKind::Brackets,
                PvDecorKind::DiagonalSlash,
            ];
            CHORUS_DECORS[(seed as usize) % CHORUS_DECORS.len()]
        }
        _ => {
            const CALM_DECORS: [PvDecorKind; 3] = [
                PvDecorKind::ArcRing,
                PvDecorKind::HorizonWave,
                PvDecorKind::Brackets,
            ];
            CALM_DECORS[(seed as usize) % CALM_DECORS.len()]
        }
    }
}

/// Entrance-only vertical settle offset in whole pixels; held lyrics stay at exact `0.0`
/// so GPUI's whole-pixel vertical glyph snapping (`SUBPIXEL_VARIANTS_Y = 1`) never judders on beats.
pub(super) fn hero_entry_offset_y(layout: PvLayoutKind, elapsed_s: f32, anim_active: bool) -> f32 {
    if !anim_active || !elapsed_s.is_finite() || elapsed_s >= CUT_ANIM_DURATION_S {
        return 0.0;
    }
    let entry_t = out_expo((elapsed_s / CUT_ANIM_DURATION_S).clamp(0.0, 1.0));
    let raw = match layout {
        PvLayoutKind::Stamp => 12.0 * (1.0 - entry_t),
        PvLayoutKind::Tategaki => -18.0 * (1.0 - entry_t),
        PvLayoutKind::BracketStage => 14.0 * (1.0 - entry_t),
        PvLayoutKind::EditorialSplit | PvLayoutKind::DiagonalCut | PvLayoutKind::TypeWipe => 0.0,
    };
    let snapped = raw.round();
    if snapped.abs() < 1.0 { 0.0 } else { snapped }
}

/// Vertical baseline for `HorizonWave`: rests at the bottom frame during lyrics and elevates
/// smoothly toward center stage during instrumental interludes.
pub(super) fn horizon_wave_y(
    center_y: f32,
    bottom_y: f32,
    is_interlude: bool,
    entry_t: f32,
) -> f32 {
    if !is_interlude {
        return bottom_y;
    }
    let t = sanitize_unit(entry_t);
    bottom_y + (center_y - bottom_y) * t
}

#[derive(Clone, Copy)]
struct JizuraBackdropSpec {
    decor: PvDecorKind,
    is_interlude: bool,
    primary: Hsla,
    accent: Hsla,
    secondary: Hsla,
    fg: Hsla,
    canvas_hex: u32,
    well_hex: u32,
    dark: bool,
    elapsed_s: f32,
    energy: f32,
    vocal: f32,
    beat_pulse: f32,
    drop_impact: f32,
    effective_fx: WaveformFxMode,
    playing: bool,
    reduce_motion: bool,
    spectrum_smooth: [f32; 64],
    stage_k: f32,
}

fn paint_trace_path(
    mut builder: PathBuilder,
    points: impl IntoIterator<Item = Point<Pixels>>,
    color: Hsla,
    window: &mut Window,
) {
    let mut iter = points.into_iter();
    let Some(first) = iter.next() else {
        return;
    };
    builder.move_to(first);
    for pt in iter {
        builder.line_to(pt);
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_jizura_backdrop(spec: JizuraBackdropSpec, bounds: Bounds<Pixels>, window: &mut Window) {
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);
    let calm_static = spec.reduce_motion || spec.effective_fx == WaveformFxMode::Off;
    let anim_active = spec.playing && !calm_static;
    let entry_t = if anim_active {
        out_expo((spec.elapsed_s / CUT_ANIM_DURATION_S).clamp(0.0, 1.0))
    } else {
        1.0
    };

    // Crisp editorial vertical tone wash that lets the GPU-blurred accent atmosphere breathe
    // underneath without introducing concentric disc banding.
    let top_bg = Hsla::from(rgb(spec.canvas_hex)).opacity(if spec.dark { 0.42 } else { 0.36 });
    let bot_bg = Hsla::from(rgb(spec.well_hex)).opacity(if spec.dark { 0.68 } else { 0.54 });
    window.paint_quad(fill(
        bounds,
        linear_gradient(
            180.0,
            linear_color_stop(top_bg, 0.0),
            linear_color_stop(bot_bg, 1.0),
        ),
    ));
    window.paint_quad(fill(
        bounds,
        linear_gradient(
            180.0,
            linear_color_stop(
                spec.primary.opacity(if spec.dark { 0.08 } else { 0.04 }),
                0.0,
            ),
            linear_color_stop(spec.primary.opacity(0.0), 0.45),
        ),
    ));

    if spec.effective_fx == WaveformFxMode::Dynamic
        && !spec.reduce_motion
        && spec.playing
        && spec.drop_impact > 0.65
    {
        let drop_strength = ((spec.drop_impact - 0.65) / 0.35).clamp(0.0, 1.0);
        let flash_decay = if spec.elapsed_s < SNAP_ECHO_DURATION_S {
            1.0 - out_expo((spec.elapsed_s / SNAP_ECHO_DURATION_S).clamp(0.0, 1.0)) * 0.45
        } else {
            0.55
        };
        let flash_alpha = (drop_strength * flash_decay * 0.13).clamp(0.0, 0.14);
        window.paint_quad(fill(bounds, spec.accent.opacity(flash_alpha)));
    }

    let center = bounds.center();
    let energy = if anim_active {
        sanitize_unit(spec.energy)
    } else {
        0.0
    };
    let beat = if anim_active && spec.effective_fx == WaveformFxMode::Dynamic {
        sanitize_unit(spec.beat_pulse)
    } else {
        0.0
    };

    let inset_x = (w * 0.035).clamp(16.0, 32.0);
    let inset_y = (h * 0.065).clamp(18.0, 36.0);
    let frame_w = (w - inset_x * 2.0).max(2.0);
    let x0 = bounds.left() + px(inset_x);
    let x1 = bounds.right() - px(inset_x);
    let y0 = bounds.top() + px(inset_y);
    let y1 = bounds.bottom() - px(inset_y);

    let hairline_color = spec.fg.opacity(if spec.dark { 0.12 } else { 0.14 });
    window.paint_quad(fill(
        Bounds::new(point(x0, y0), size(px(frame_w), px(1.0))),
        hairline_color,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x0, y1), size(px(frame_w), px(1.0))),
        hairline_color,
    ));

    let cross_alpha = (if spec.dark { 0.42 } else { 0.48 } + 0.24 * beat).clamp(0.0, 0.88);
    let cross_color = spec.accent.opacity(cross_alpha);
    for (cx_pt, cy_pt) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        window.paint_quad(fill(
            Bounds::new(point(cx_pt - px(5.0), cy_pt), size(px(10.0), px(1.0))),
            cross_color,
        ));
        window.paint_quad(fill(
            Bounds::new(point(cx_pt, cy_pt - px(5.0)), size(px(1.0), px(10.0))),
            cross_color,
        ));
    }

    match spec.decor {
        PvDecorKind::ArcRing => {
            let min_dim = w.min(h);
            let r1 = min_dim * 0.34;
            let r2 = min_dim * 0.41;
            let start_a1 = -FRAC_PI_2 + 0.35;
            let sweep1 = (PI * 1.12) * (0.28 + 0.72 * entry_t);
            let steps = 40usize;
            let arc1 = (0..=steps).map(|i| {
                let a = start_a1 + sweep1 * (i as f32 / steps as f32);
                let (sin, cos) = a.sin_cos();
                center + point(px(r1 * cos), px(r1 * sin))
            });
            paint_trace_path(
                PathBuilder::stroke(px(1.2)),
                arc1,
                spec.accent.opacity(0.36 + 0.18 * beat),
                window,
            );
            let tip_a = start_a1 + sweep1;
            let (tsin, tcos) = tip_a.sin_cos();
            let tip = center + point(px(r1 * tcos), px(r1 * tsin));
            let tip_r = 2.0 + 1.0 * beat;
            window.paint_quad(
                fill(
                    Bounds::new(
                        tip - point(px(tip_r), px(tip_r)),
                        size(px(tip_r * 2.0), px(tip_r * 2.0)),
                    ),
                    spec.accent.opacity((0.82 + 0.18 * beat).clamp(0.0, 1.0)),
                )
                .corner_radii(px(tip_r)),
            );

            let start_a2 = start_a1 + PI;
            let sweep2 = (PI * 0.62) * (0.30 + 0.70 * entry_t);
            let arc2 = (0..=28).map(|i| {
                let a = start_a2 + sweep2 * (i as f32 / 28.0);
                let (sin, cos) = a.sin_cos();
                center + point(px(r2 * cos), px(r2 * sin))
            });
            paint_trace_path(
                PathBuilder::stroke(px(1.0)),
                arc2,
                spec.secondary.opacity(0.24 + 0.12 * beat),
                window,
            );
        }
        PvDecorKind::Brackets => {
            let spread = 16.0 * (1.0 - entry_t);
            let bw = (w * 0.70).clamp(220.0, 820.0 * spec.stage_k) + spread * 2.0;
            let bh = (h * 0.50).clamp(150.0, 340.0 * spec.stage_k) + spread;
            let left = center.x - px(bw * 0.5);
            let right = center.x + px(bw * 0.5);
            let top = center.y - px(bh * 0.5);
            let bottom = center.y + px(bh * 0.5);
            let arm = (20.0 * spec.stage_k).round();
            let thick = 2.0_f32;
            let b_color = spec.accent.opacity((0.52 + 0.20 * beat).clamp(0.0, 0.85));
            for (hx, hy, vx, vy) in [
                (left, top, left, top),
                (right - px(arm), top, right - px(thick), top),
                (left, bottom - px(thick), left, bottom - px(arm)),
                (
                    right - px(arm),
                    bottom - px(thick),
                    right - px(thick),
                    bottom - px(arm),
                ),
            ] {
                window.paint_quad(fill(
                    Bounds::new(point(hx, hy), size(px(arm), px(thick))),
                    b_color,
                ));
                window.paint_quad(fill(
                    Bounds::new(point(vx, vy), size(px(thick), px(arm))),
                    b_color,
                ));
            }
        }
        PvDecorKind::DiagonalSlash => {
            let span_x = (w * 0.36).clamp(160.0, 420.0 * spec.stage_k) * entry_t;
            let span_y = (h * 0.32).clamp(110.0, 260.0 * spec.stage_k) * entry_t;
            let p0 = center + point(px(-span_x * 0.6), px(span_y * 0.6));
            let p1 = center + point(px(span_x * 0.6), px(-span_y * 0.6));
            paint_trace_path(
                PathBuilder::stroke(px(1.5)),
                [p0, p1],
                spec.accent.opacity((0.40 + 0.20 * beat).clamp(0.0, 0.78)),
                window,
            );
            let offset = point(px(12.0), px(12.0));
            paint_trace_path(
                PathBuilder::stroke(px(1.0)),
                [p0 + offset, p1 + offset],
                spec.secondary
                    .opacity((0.22 + 0.14 * beat).clamp(0.0, 0.50)),
                window,
            );
        }
        PvDecorKind::StarSparks => {
            let pop = if anim_active {
                out_back((spec.elapsed_s / CUT_ANIM_DURATION_S).clamp(0.0, 1.0), 1.4)
                    .clamp(0.0, 1.15)
            } else {
                1.0
            };
            let spark_coords = [
                (0.14_f32, 0.24_f32, 13.0_f32),
                (0.86, 0.26, 10.0),
                (0.16, 0.74, 10.0),
                (0.84, 0.72, 14.0),
            ];
            for (fx, fy, base_arm) in spark_coords {
                let arm = (base_arm * pop + 3.0 * beat).max(4.0);
                let sx = bounds.left() + px(w * fx);
                let sy = bounds.top() + px(h * fy);
                let spark_color = spec.accent.opacity(0.42 + 0.18 * beat);
                window.paint_quad(fill(
                    Bounds::new(
                        point(sx - px(arm), sy - px(0.75)),
                        size(px(arm * 2.0), px(1.5)),
                    ),
                    spark_color,
                ));
                window.paint_quad(fill(
                    Bounds::new(
                        point(sx - px(0.75), sy - px(arm)),
                        size(px(1.5), px(arm * 2.0)),
                    ),
                    spark_color,
                ));
                window.paint_quad(fill(
                    Bounds::new(point(sx - px(1.5), sy - px(1.5)), size(px(3.0), px(3.0))),
                    spec.fg.opacity(0.65),
                ));
            }
        }
        PvDecorKind::HorizonWave => {
            let bottom_y = f32::from(y1) - 16.0;
            let wave_y = px(horizon_wave_y(
                f32::from(center.y),
                bottom_y,
                spec.is_interlude,
                entry_t,
            ));
            let wave_w = if spec.is_interlude {
                (frame_w * 0.76).clamp(240.0, 880.0)
            } else {
                frame_w
            };
            let wave_x0 = if spec.is_interlude {
                center.x - px(wave_w * 0.5)
            } else {
                x0
            };
            let count = if spec.is_interlude { 64usize } else { 48usize };
            let amp_max = if anim_active {
                let vocal = sanitize_unit(spec.vocal);
                if spec.is_interlude {
                    8.0 + 30.0 * (energy * 0.60 + vocal * 0.20 + beat * 0.20)
                } else {
                    4.0 + 18.0 * (energy * 0.55 + vocal * 0.30 + beat * 0.15)
                }
            } else {
                0.0
            };

            if spec.is_interlude {
                window.paint_quad(fill(
                    Bounds::new(point(wave_x0, wave_y), size(px(wave_w), px(1.0))),
                    spec.fg.opacity(if spec.dark { 0.14 } else { 0.16 }),
                ));
                let node_color = spec.accent.opacity(0.75 + 0.20 * beat);
                for end_x in [wave_x0, wave_x0 + px(wave_w)] {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(end_x - px(1.5), wave_y - px(4.0)),
                            size(px(3.0), px(9.0)),
                        ),
                        node_color,
                    ));
                }
                let echo_pts = (0..count).map(|i| {
                    let frac = i as f32 / (count - 1) as f32;
                    let x = wave_x0 + px(wave_w * frac);
                    let bin = ((i * 64) / count + 4).min(63);
                    let s = sanitize_unit(spec.spectrum_smooth[bin]);
                    let env = (frac * PI).sin();
                    let sign = if i % 2 == 0 { -1.0 } else { 1.0 };
                    let dy = sign * s * amp_max * 0.58 * env;
                    point(x, wave_y + px(dy))
                });
                paint_trace_path(
                    PathBuilder::stroke(px(1.1)),
                    echo_pts,
                    spec.secondary.opacity(if anim_active {
                        0.30 + 0.14 * beat
                    } else {
                        0.16
                    }),
                    window,
                );
            }

            let pts = (0..count).map(|i| {
                let frac = i as f32 / (count - 1) as f32;
                let x = wave_x0 + px(wave_w * frac);
                let bin = (i * 64) / count;
                let s = sanitize_unit(spec.spectrum_smooth[bin]);
                let env = (frac * PI).sin();
                let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                let dy = sign * s * amp_max * env;
                point(x, wave_y + px(dy))
            });
            let stroke_w = if spec.is_interlude { 1.8 } else { 1.5 };
            let stroke_alpha = if anim_active {
                let base = if spec.is_interlude { 0.72 } else { 0.54 };
                (base + 0.20 * beat).clamp(0.0, 0.96)
            } else {
                0.28
            };
            paint_trace_path(
                PathBuilder::stroke(px(stroke_w)),
                pts,
                spec.accent.opacity(stroke_alpha),
                window,
            );
        }
    }
}

fn format_tabular_clock_ds(ms: u64) -> String {
    let tenths = (ms / 100) % 10;
    let total_s = ms / 1000;
    let mins = total_s / 60;
    let secs = total_s % 60;
    format!("{mins:02}:{secs:02}.{tenths}")
}

fn section_badge_text(kind: Option<WaveformSectionKind>, cut_index: usize) -> String {
    let cut_num = cut_index + 1;
    match kind {
        Some(WaveformSectionKind::Intro) => format!("[ INTRO ] · CUT {cut_num:02}"),
        Some(WaveformSectionKind::Verse) => format!("[ VERSE ] · CUT {cut_num:02}"),
        Some(WaveformSectionKind::Chorus) => format!("[ CHORUS ] · CUT {cut_num:02}"),
        Some(WaveformSectionKind::Drop) => format!("[ DROP ] · CUT {cut_num:02}"),
        Some(WaveformSectionKind::Bridge) => format!("[ BRIDGE ] · CUT {cut_num:02}"),
        Some(WaveformSectionKind::Outro) => format!("[ OUTRO ] · CUT {cut_num:02}"),
        None => format!("CUT {cut_num:02}"),
    }
}

fn vertical_glyph(unit: &str) -> (&str, bool) {
    match unit {
        "ー" | "―" | "—" => ("︱", false),
        "…" => ("⋮", false),
        "「" => ("﹁", false),
        "」" => ("﹂", false),
        "『" => ("﹃", false),
        "』" => ("﹄", false),
        "（" | "(" => ("︵", false),
        "）" | ")" => ("︶", false),
        "、" | "。" | "," | "." => (unit, true),
        _ => (unit, false),
    }
}

fn compute_snap_echo_dx(
    elapsed_s: f32,
    drop_impact: f32,
    effective_fx: WaveformFxMode,
    is_playing: bool,
    reduce_motion: bool,
) -> (f32, f32) {
    if effective_fx != WaveformFxMode::Dynamic || !is_playing || reduce_motion {
        return (0.0, 0.0);
    }
    let entry_echo = if (0.0..SNAP_ECHO_DURATION_S).contains(&elapsed_s) {
        1.0 - out_expo(elapsed_s / SNAP_ECHO_DURATION_S)
    } else {
        0.0
    };
    let drop_echo = if drop_impact > 0.35 {
        ((drop_impact - 0.35) / 0.65).clamp(0.0, 1.0) * 0.65
    } else {
        0.0
    };
    let strength = entry_echo.max(drop_echo).clamp(0.0, 1.0);
    let dx = 7.0 * strength;
    if dx < 0.4 {
        (0.0, 0.0)
    } else {
        (dx, 0.30 * strength)
    }
}

#[derive(Clone, Copy)]
struct EditorialTextSpec {
    font_px: f32,
    line_h_px: f32,
    weight: FontWeight,
    echo_dx: f32,
    echo_alpha: f32,
    cyan: Hsla,
    amber: Hsla,
    center_align: bool,
}

fn render_editorial_text_with_echo(
    text: String,
    runs: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    spec: EditorialTextSpec,
) -> AnyElement {
    let main = StyledText::new(text.clone()).with_highlights(runs);
    let align_div = |d: gpui::Div| {
        if spec.center_align {
            d.text_center()
        } else {
            d.text_left()
        }
    };
    div()
        .relative()
        .min_w_0()
        .text_size(px(spec.font_px))
        .line_height(px(spec.line_h_px))
        .font_weight(spec.weight)
        .when(spec.echo_dx >= 0.4, |wrap| {
            wrap.child(
                align_div(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(-spec.echo_dx))
                        .w_full()
                        .whitespace_normal()
                        .text_color(spec.cyan.opacity(spec.echo_alpha)),
                )
                .child(text.clone()),
            )
            .child(
                align_div(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(spec.echo_dx))
                        .w_full()
                        .whitespace_normal()
                        .text_color(spec.amber.opacity(spec.echo_alpha)),
                )
                .child(text),
            )
        })
        .child(align_div(div().relative().min_w_0()).child(main))
        .into_any_element()
}

pub(super) fn render_jizura_kinetic_stage(
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    input: JizuraStageInput<'_>,
) -> AnyElement {
    let p = input.palette;
    let calm_static = input.reduce_motion || input.choreo.effective_fx == WaveformFxMode::Off;
    let anim_active = input.is_playing && !calm_static;
    if anim_active && input.elapsed_s < 0.34 {
        window.request_animation_frame();
    }

    let seed_src = input
        .track_id
        .or(input.track_title)
        .unwrap_or("rytm-jizura");
    let track_seed = fnv1a_hash(seed_src.as_bytes());
    let cut_idx = input.active_index.unwrap_or(0);
    let active_text = input.active_line.map_or("", |l| l.text.trim());
    let is_interlude = input.active_line.is_none() || active_text.is_empty();

    let plan = build_cut_plan(
        track_seed,
        cut_idx,
        active_text,
        input.cut_section_kind,
        input.cut_energy,
        input.cut_is_climax,
        input.stage_w,
        input.stage_h,
        input.user_scale,
    );
    let stage_k = plan.stage.k();
    let em = plan.em();

    let backdrop_spec = JizuraBackdropSpec {
        decor: if is_interlude {
            PvDecorKind::HorizonWave
        } else {
            plan.decor
        },
        is_interlude,
        primary: input.primary,
        accent: input.luminous,
        secondary: input.secondary,
        fg: rgb(p.foreground).into(),
        canvas_hex: p.canvas,
        well_hex: p.well,
        dark: p.dark,
        elapsed_s: input.elapsed_s,
        energy: input.choreo.energy,
        vocal: input.choreo.vocal,
        beat_pulse: input.choreo.beat_pulse,
        drop_impact: input.choreo.drop_impact,
        effective_fx: input.choreo.effective_fx,
        playing: input.is_playing,
        reduce_motion: input.reduce_motion,
        spectrum_smooth: *input.spectrum_smooth,
        stage_k,
    };

    let meta_alpha = if p.dark { 0.46 } else { 0.54 };
    let meta_color = rgb(p.foreground).alpha(meta_alpha);
    let beat_glow = if anim_active && input.choreo.effective_fx == WaveformFxMode::Dynamic {
        sanitize_unit(input.choreo.beat_pulse)
    } else {
        0.0
    };
    let top_left_meta = match (input.track_artist, input.track_title) {
        (Some(a), Some(t)) if !a.is_empty() && !t.is_empty() => format!("{a} — {t}"),
        (_, Some(t)) if !t.is_empty() => t.to_owned(),
        _ => "RYTM STAGE".to_owned(),
    };
    let top_center_meta = if is_interlude {
        match input.section_kind {
            Some(WaveformSectionKind::Intro) => "[ INTRO ]".to_owned(),
            Some(WaveformSectionKind::Outro) => "[ OUTRO ]".to_owned(),
            Some(WaveformSectionKind::Bridge) => "[ BRIDGE ]".to_owned(),
            Some(WaveformSectionKind::Drop) => "[ DROP ]".to_owned(),
            _ => "[ INTERLUDE ]".to_owned(),
        }
    } else {
        section_badge_text(input.section_kind, cut_idx)
    };
    let top_right_bpm = input
        .bpm
        .filter(|b| b.is_finite() && (20.0..=300.0).contains(b))
        .map(|b| format!("{} BPM", b.round() as u32));
    let bottom_right_clock = format_tabular_clock_ds(input.clock_ms);

    let inset_x = (input.stage_w * 0.035).clamp(16.0, 32.0);
    let inset_y = (input.stage_h * 0.065).clamp(18.0, 36.0);

    let watermark_alpha = if anim_active && input.choreo.drop_impact > 0.4 {
        0.07
    } else if anim_active && input.choreo.anticipation > 0.2 {
        0.045
    } else if input.is_climax {
        0.065
    } else {
        0.052
    };
    let watermark_el = (!is_interlude)
        .then_some(())
        .and(plan.watermark.as_ref())
        .map(|ch| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(plan.watermark_font_px))
                        .line_height(px(plan.watermark_font_px))
                        .font_weight(FontWeight::BLACK)
                        .text_color(rgb(p.foreground).alpha(watermark_alpha))
                        .child(ch.clone()),
                )
        });

    let hero_el: AnyElement = if is_interlude {
        let gap_ms = input
            .next_line
            .map(|l| l.time_ms.saturating_sub(input.clock_ms));
        let count_in = gap_ms
            .filter(|&g| g <= 5_000)
            .map(|g| ((g as f32) / 1000.0).ceil().clamp(1.0, 5.0) as u32);
        let upcoming_preview = input.next_line.map(|line| {
            let time = line.time_ms;
            let offset_ms = input.offset_ms;
            let imminent = gap_ms.is_some_and(|g| g <= 5_000);
            let approaching = gap_ms.is_some_and(|g| g <= 10_000);
            let preview_alpha = if imminent {
                0.86
            } else if approaching {
                0.56
            } else {
                0.34
            };
            let preview_px = quantize_font_px(18.0 * stage_k * input.user_scale.clamp(0.85, 1.35));
            div()
                .id("stage-kinetic-next")
                .max_w(px((input.stage_w * 0.72).clamp(240.0, 740.0 * stage_k)))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .cursor_pointer()
                .hover(|s| s.opacity(1.0))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let seek_ms = lyric_seek_ms(time, offset_ms);
                    seek_stage_to(app, seek_ms, cx);
                }))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_features(tabular_nums())
                        .text_color(if imminent {
                            input.luminous.opacity(0.92)
                        } else {
                            rgb(p.foreground).alpha(0.36).into()
                        })
                        .child(if let Some(sec) = count_in {
                            format!("UPCOMING · IN {sec}")
                        } else {
                            "UPCOMING".to_owned()
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_center()
                        .text_size(px(preview_px))
                        .line_height(px(preview_px * 1.28))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.foreground).alpha(preview_alpha))
                        .child(line.text.clone()),
                )
        });
        div()
            .id("stage-kinetic-interlude")
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(p.foreground).alpha(if p.dark { 0.14 } else { 0.16 }))
                    .bg(rgb(p.canvas).alpha(if p.dark { 0.44 } else { 0.56 }))
                    .child(
                        div()
                            .size(px(5.0))
                            .rounded_full()
                            .bg(input.luminous.opacity(0.65 + 0.35 * beat_glow)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_features(tabular_nums())
                            .text_color(rgb(p.foreground).alpha(0.76))
                            .child(input.interlude_label.to_owned()),
                    ),
            )
            // Reserve center vertical band so the elevated HorizonWave oscilloscope cuts cleanly
            // across center stage without colliding with the editorial tag or upcoming preview.
            .child(div().h(px(124.0)))
            .child(
                div()
                    .min_h(px(44.0 * stage_k))
                    .flex()
                    .items_start()
                    .justify_center()
                    .children(upcoming_preview),
            )
            .into_any_element()
    } else if let Some(line) = input.active_line {
        let sweep = line_sweep_progress(line, input.next_raw_time_ms, input.clock_ms);
        let line_end = line.end_ms.or(input.next_raw_time_ms);
        let (display_text, base_runs) = if line.words.iter().any(|w| !w.text.trim().is_empty()) {
            build_kinetic_word_highlight_runs_with_vocal(
                &line.words,
                line_end,
                input.clock_ms,
                p.foreground,
                input.luminous,
                p.dark,
                input.choreo.vocal_glow_mix_scale,
                input.choreo.vocal_glow_luma_boost,
            )
        } else {
            let runs = build_kinetic_line_sweep_highlight_runs_with_vocal(
                &line.text,
                sweep,
                p.foreground,
                input.luminous,
                p.dark,
                input.choreo.vocal_glow_mix_scale,
                input.choreo.vocal_glow_luma_boost,
            );
            (line.text.clone(), runs)
        };

        let particle_ranges = if plan.layout != PvLayoutKind::Stamp && plan.is_japanese {
            find_japanese_particle_ranges(&display_text)
        } else {
            Vec::new()
        };
        let runs = apply_particle_attenuation(base_runs, &particle_ranges, 0.78);

        let entry_t = if anim_active {
            out_expo((input.elapsed_s / CUT_ANIM_DURATION_S).clamp(0.0, 1.0))
        } else {
            1.0
        };
        let offset_y = hero_entry_offset_y(plan.layout, input.elapsed_s, anim_active);
        let (echo_dx, echo_alpha) = compute_snap_echo_dx(
            input.elapsed_s,
            input.choreo.drop_impact,
            input.choreo.effective_fx,
            input.is_playing,
            input.reduce_motion,
        );
        let cyan: Hsla = rgb(0x38bdf8).into();
        let amber: Hsla = rgb(0xf59e0b).into();

        let (a, b) = pv_phrase_ranges(&display_text);
        let a_runs = slice_highlight_runs(&runs, a.start, a.end);
        let phrase_a = &display_text[a];
        let b_parts = b.map(|range| {
            let runs = slice_highlight_runs(&runs, range.start, range.end);
            (display_text[range].to_owned(), runs)
        });

        let translation_el = line
            .translation
            .as_ref()
            .filter(|t| !t.trim().is_empty())
            .map(|tr| {
                div()
                    .max_w(px((input.stage_w * 0.78).clamp(240.0, 820.0 * stage_k)))
                    .text_center()
                    .text_size(px(plan.secondary_font_px))
                    .line_height(px(plan.secondary_font_px * 1.28))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(p.secondary_text).alpha(0.84))
                    .child(tr.clone())
            });

        let hero_text_spec = EditorialTextSpec {
            font_px: plan.hero_font_px,
            line_h_px: plan.hero_line_h_px,
            weight: FontWeight::EXTRA_BOLD,
            echo_dx,
            echo_alpha,
            cyan,
            amber,
            center_align: true,
        };
        let cut_body: AnyElement = match plan.layout {
            PvLayoutKind::Stamp => {
                let (lead_el, stamp_text) = match b_parts {
                    Some((pb, _)) => (
                        Some(render_editorial_text_with_echo(
                            phrase_a.to_owned(),
                            a_runs,
                            EditorialTextSpec {
                                font_px: plan.lead_font_px,
                                line_h_px: plan.lead_font_px * 1.2,
                                weight: FontWeight::SEMIBOLD,
                                echo_dx: 0.0,
                                echo_alpha: 0.0,
                                cyan,
                                amber,
                                center_align: true,
                            },
                        )),
                        pb,
                    ),
                    None => (None, display_text.clone()),
                };
                div()
                    .relative()
                    .top(px(offset_y))
                    .max_w(px(plan.measure_px))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(spaced(10.0, em)))
                    .when_some(lead_el, |col, lead| col.child(lead))
                    .child(
                        div()
                            .px(px(spaced(18.0, em)))
                            .py(px(spaced(6.0, em)))
                            .rounded(px(2.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.on_accent))
                            .text_size(px(plan.hero_font_px))
                            .line_height(px(plan.hero_line_h_px))
                            .font_weight(FontWeight::BLACK)
                            .text_center()
                            .child(stamp_text),
                    )
                    .children(translation_el)
                    .into_any_element()
            }
            PvLayoutKind::Tategaki => {
                let vertical_src = if b_parts.is_some() {
                    phrase_a
                } else {
                    trim_subslice(&display_text)
                };
                let all_units = split_editorial_units(&display_text).len().max(1);
                let units = split_editorial_units(vertical_src);
                let total_u = units.len().max(1);
                let active_u = ((sweep * all_units as f32).floor() as usize).min(total_u + 1);
                let unsung_a = if p.dark { 0.28 } else { 0.34 };
                let cell_px = plan.hero_font_px;
                let rule_h = (total_u as f32 * plan.hero_line_h_px * entry_t).max(16.0);

                let v_col = div()
                    .relative()
                    .top(px(offset_y))
                    .flex()
                    .flex_col()
                    .items_center()
                    .children(units.into_iter().enumerate().map(|(u_ix, unit)| {
                        let (glyph, is_corner_punct) = vertical_glyph(unit);
                        let is_particle = unit.chars().count() == 1
                            && unit.chars().next().is_some_and(is_particle_char)
                            && u_ix > 0
                            && u_ix + 1 < total_u;
                        let cell_color: Hsla = if u_ix < active_u {
                            let mut c: Hsla = rgb(p.foreground).into();
                            if is_particle {
                                c.a = 0.78;
                            }
                            c
                        } else if u_ix == active_u {
                            input.luminous
                        } else {
                            let a = if is_particle {
                                unsung_a * 0.82
                            } else {
                                unsung_a
                            };
                            rgb(p.foreground).alpha(a).into()
                        };
                        let weight = if is_particle {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::EXTRA_BOLD
                        };
                        div()
                            .w(px(cell_px * TATEGAKI_CELL_W_EM))
                            .h(px(plan.hero_line_h_px))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(cell_px))
                            .line_height(px(plan.hero_line_h_px))
                            .font_weight(weight)
                            .text_color(cell_color)
                            .when(is_corner_punct, |c| {
                                c.pl(px(cell_px * 0.34)).pb(px(cell_px * 0.22))
                            })
                            .child(glyph.to_owned())
                    }));

                // The latter half stays part of the sung line: lead size, same sweep runs.
                let side_phrase = b_parts.map(|(pb, pb_runs)| {
                    div().max_w(px(plan.tategaki_side_max_w())).child(
                        render_editorial_text_with_echo(
                            pb,
                            pb_runs,
                            EditorialTextSpec {
                                font_px: plan.lead_font_px,
                                line_h_px: plan.lead_font_px * 1.22,
                                weight: FontWeight::SEMIBOLD,
                                echo_dx: 0.0,
                                echo_alpha: 0.0,
                                cyan,
                                amber,
                                center_align: false,
                            },
                        ),
                    )
                });

                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(spaced(12.0, em)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(spaced(16.0, em)))
                            .child(v_col)
                            .child(
                                div()
                                    .w(px(1.5))
                                    .h(px(rule_h))
                                    .bg(input.luminous.opacity(0.85)),
                            )
                            .children(side_phrase),
                    )
                    .children(translation_el)
                    .into_any_element()
            }
            PvLayoutKind::EditorialSplit => {
                let rule_w = ((input.stage_w * 0.42).clamp(160.0, 460.0 * em) * entry_t).max(8.0);
                let (lead_el, main_text_s, main_runs) = match b_parts {
                    Some((pb, pb_runs)) => (
                        Some(render_editorial_text_with_echo(
                            phrase_a.to_owned(),
                            a_runs,
                            EditorialTextSpec {
                                font_px: plan.lead_font_px,
                                line_h_px: plan.lead_font_px * 1.22,
                                weight: FontWeight::MEDIUM,
                                echo_dx: 0.0,
                                echo_alpha: 0.0,
                                cyan,
                                amber,
                                center_align: true,
                            },
                        )),
                        pb,
                        pb_runs,
                    ),
                    None => (None, display_text.clone(), runs),
                };
                div()
                    .max_w(px(plan.measure_px))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(spaced(10.0, em)))
                    .when_some(lead_el, |col, el| col.child(el))
                    .child(
                        div()
                            .w(px(rule_w))
                            .h(px(1.5))
                            .bg(input.luminous.opacity(0.90)),
                    )
                    .child(render_editorial_text_with_echo(
                        main_text_s,
                        main_runs,
                        hero_text_spec,
                    ))
                    .children(translation_el)
                    .into_any_element()
            }
            PvLayoutKind::BracketStage => div()
                .relative()
                .top(px(offset_y))
                .opacity(if anim_active {
                    0.2 + 0.8 * entry_t
                } else {
                    1.0
                })
                .max_w(px(plan.measure_px))
                .px(px(spaced(24.0, em)))
                .py(px(spaced(10.0, em)))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(spaced(8.0, em)))
                .child(render_editorial_text_with_echo(
                    display_text.clone(),
                    runs,
                    hero_text_spec,
                ))
                .children(translation_el)
                .into_any_element(),
            PvLayoutKind::DiagonalCut => {
                let slice_t = if anim_active {
                    out_quart((input.elapsed_s / 0.26).clamp(0.0, 1.0))
                } else {
                    1.0
                };
                let shear_dx = spaced(28.0, em);
                let enter_dx = spaced(44.0, em) * (1.0 - slice_t);
                let (top_str, top_runs, bot_str, bot_runs) = match b_parts {
                    Some((pb, pb_runs)) => (phrase_a.to_owned(), a_runs, pb, pb_runs),
                    None => match diagonal_split_at(&display_text) {
                        Some(mid) => (
                            display_text[..mid].to_owned(),
                            slice_highlight_runs(&runs, 0, mid),
                            display_text[mid..].to_owned(),
                            slice_highlight_runs(&runs, mid, display_text.len()),
                        ),
                        None => (
                            display_text.clone(),
                            runs.clone(),
                            String::new(),
                            Vec::new(),
                        ),
                    },
                };
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(spaced(6.0, em)))
                    .child(
                        div()
                            .relative()
                            .left(px(-shear_dx - enter_dx))
                            .max_w(px(plan.measure_px))
                            .child(render_editorial_text_with_echo(
                                top_str,
                                top_runs,
                                hero_text_spec,
                            )),
                    )
                    .when(!bot_str.is_empty(), |col| {
                        col.child(
                            div()
                                .relative()
                                .left(px(shear_dx + enter_dx))
                                .max_w(px(plan.measure_px))
                                .child(render_editorial_text_with_echo(
                                    bot_str,
                                    bot_runs,
                                    hero_text_spec,
                                )),
                        )
                    })
                    .children(translation_el)
                    .into_any_element()
            }
            PvLayoutKind::TypeWipe => {
                let wipe_frac = if anim_active {
                    in_out_expo((input.elapsed_s / CUT_ANIM_DURATION_S).clamp(0.0, 1.0))
                } else {
                    1.0
                };
                let cursor_visible = anim_active && wipe_frac < 0.99;
                div()
                    .relative()
                    .max_w(px((input.stage_w * 0.82).clamp(260.0, 960.0 * stage_k)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(spaced(8.0, em)))
                    .child(
                        div()
                            .relative()
                            .overflow_hidden()
                            .child(
                                div()
                                    .opacity(if wipe_frac < 0.05 { 0.0 } else { 1.0 })
                                    .child(render_editorial_text_with_echo(
                                        display_text.clone(),
                                        runs,
                                        hero_text_spec,
                                    )),
                            )
                            .when(cursor_visible, |wrap| {
                                wrap.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(gpui::relative(wipe_frac))
                                        .w(px(2.0))
                                        .bg(input.luminous),
                                )
                            }),
                    )
                    .children(translation_el)
                    .into_any_element()
            }
        };

        let time = line.time_ms;
        let offset_ms = input.offset_ms;
        div()
            .id("stage-kinetic-hero")
            .cursor_pointer()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |app, _, _, cx| {
                let seek_ms = lyric_seek_ms(time, offset_ms);
                seek_stage_to(app, seek_ms, cx);
            }))
            .child(cut_body)
            .into_any_element()
    } else {
        div().into_any_element()
    };

    let context_px = plan.stage.context_font_px;
    let context_line_h = (context_px * 1.38).round();
    let prev_el = (!is_interlude)
        .then_some(())
        .and(input.prev_line)
        .filter(|_| input.stage_h >= 500.0)
        .map(|line| {
            let time = line.time_ms;
            let offset_ms = input.offset_ms;
            div()
                .id("stage-kinetic-prev")
                .max_w(px(640.0 * stage_k))
                .truncate()
                .text_center()
                .text_size(px(context_px))
                .line_height(px(context_line_h))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(p.foreground).alpha(0.18))
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(p.foreground).alpha(0.55)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let seek_ms = lyric_seek_ms(time, offset_ms);
                    seek_stage_to(app, seek_ms, cx);
                }))
                .child(line.text.clone())
        });

    let next_el = (!is_interlude)
        .then_some(())
        .and(input.next_line)
        .map(|line| {
            let time = line.time_ms;
            let offset_ms = input.offset_ms;
            let imminent = input.is_playing && line.time_ms.saturating_sub(input.clock_ms) <= 600;
            let next_alpha = if imminent { 0.56 } else { 0.30 };
            div()
                .id("stage-kinetic-next")
                .max_w(px(680.0 * stage_k))
                .truncate()
                .text_center()
                .text_size(px(context_px))
                .line_height(px(context_line_h))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(p.foreground).alpha(next_alpha))
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(p.foreground).alpha(0.68)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let seek_ms = lyric_seek_ms(time, offset_ms);
                    seek_stage_to(app, seek_ms, cx);
                }))
                .child(line.text.clone())
        });

    let energy_glow = if anim_active {
        sanitize_unit(input.choreo.energy)
    } else {
        0.0
    };
    let primary_orb_alpha = if p.dark {
        (0.22 + 0.08 * energy_glow + 0.05 * beat_glow).clamp(0.0, 0.36)
    } else {
        (0.10 + 0.04 * energy_glow).clamp(0.0, 0.16)
    };
    let secondary_orb_alpha = if p.dark {
        (0.18 + 0.07 * energy_glow + 0.06 * beat_glow).clamp(0.0, 0.34)
    } else {
        (0.08 + 0.04 * energy_glow).clamp(0.0, 0.14)
    };

    let atmosphere_el = div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top(px(-90.0))
                .left(px(-70.0))
                .size(px(280.0))
                .rounded_full()
                .shadow(vec![BoxShadow {
                    color: input.primary.opacity(primary_orb_alpha),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(180.0),
                    spread_radius: px(44.0),
                    inset: false,
                }]),
        )
        .child(
            div()
                .absolute()
                .bottom(px(-100.0))
                .right(px(-70.0))
                .size(px(280.0))
                .rounded_full()
                .shadow(vec![BoxShadow {
                    color: input.secondary.opacity(secondary_orb_alpha),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(180.0),
                    spread_radius: px(36.0),
                    inset: false,
                }]),
        );

    let (top_right_slot, bottom_left_slot) = if input.full_bleed {
        (None, top_right_bpm)
    } else {
        (top_right_bpm, None)
    };

    div()
        .id("stage-kinetic-body")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .h_full()
        .overflow_hidden()
        .bg(rgb(p.canvas))
        .when(!input.full_bleed, |view| view.rounded(px(4.0)))
        .child(atmosphere_el)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_jizura_backdrop(backdrop_spec, bounds, window);
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .children(watermark_el)
        .child(
            div()
                .relative()
                .size_full()
                .px(px(inset_x + 8.0))
                .py(px(inset_y + 6.0))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .text_size(px(11.0))
                        .font_features(tabular_nums())
                        .text_color(meta_color)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div().flex_none().size(px(6.0)).rounded_full().bg(input
                                        .luminous
                                        .opacity((0.55 + 0.45 * beat_glow).clamp(0.0, 1.0))),
                                )
                                .child(div().min_w_0().truncate().child(top_left_meta)),
                        )
                        .child(div().flex_none().child(top_center_meta))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .justify_end()
                                .children(top_right_slot),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .when(input.full_bleed, |col| col.pb(px(46.0)))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(plan.stage.stack_gap_px))
                        .children(prev_el)
                        .child(hero_el)
                        .children(next_el),
                )
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(11.0))
                        .font_features(tabular_nums())
                        .text_color(meta_color)
                        .child(div().children(bottom_left_slot))
                        .child(bottom_right_clock),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easings_hit_exact_endpoints_and_bounds() {
        assert_eq!(out_expo(0.0), 0.0);
        assert_eq!(out_expo(1.0), 1.0);
        assert!(out_expo(0.5) > 0.9);

        assert_eq!(in_out_expo(0.0), 0.0);
        assert_eq!(in_out_expo(1.0), 1.0);
        assert!((in_out_expo(0.5) - 0.5).abs() < 1e-5);

        assert_eq!(out_back(0.0, 1.7), 0.0);
        assert_eq!(out_back(1.0, 1.7), 1.0);
        assert!(out_back(0.6, 1.7) > 1.0);

        assert_eq!(out_quart(0.0), 0.0);
        assert_eq!(out_quart(1.0), 1.0);
    }

    #[test]
    fn quantize_font_px_emits_only_lyric_ladder_values() {
        let lyric_buckets = &FONT_LADDER_PX[..LYRIC_LADDER_COUNT];
        for raw in [
            -10.0_f32,
            0.0,
            11.0,
            15.4,
            26.5,
            44.0,
            68.0,
            120.0,
            500.0,
            f32::NAN,
        ] {
            let q = quantize_font_px(raw);
            assert!(
                lyric_buckets.contains(&q),
                "quantized {raw} -> {q} must be inside lyric ladder"
            );
            assert_ne!(q, 180.0);
            assert_ne!(q, 220.0);
        }

        // Across varying beat/drop/energy inputs, font size never drifts continuously.
        let p_calm = build_cut_plan(
            42,
            2,
            "星が降る夜に",
            Some(WaveformSectionKind::Verse),
            0.15,
            false,
            960.0,
            600.0,
            1.0,
        );
        let p_hot = build_cut_plan(
            42,
            2,
            "星が降る夜に",
            Some(WaveformSectionKind::Verse),
            0.98,
            false,
            960.0,
            600.0,
            1.0,
        );
        assert!(lyric_buckets.contains(&p_calm.hero_font_px));
        assert!(lyric_buckets.contains(&p_hot.hero_font_px));
        assert_eq!(p_calm.hero_font_px, p_hot.hero_font_px);
    }

    #[test]
    fn phrase_offsets_stay_in_the_source_for_empty_or_repeated_words() {
        for text in ["", "   ", "　 ", "\t\n"] {
            assert_eq!(pv_phrase_ranges(text), (text.len()..text.len(), None));
        }
        let text = "　東京の夜 ／ 東京の夜  ";
        let (a, b) = pv_phrase_ranges(text);
        let b = b.unwrap();
        assert_eq!(&text[a.clone()], "東京の夜");
        assert_eq!(&text[b.clone()], "東京の夜");
        assert!(b.start > a.end);
    }

    #[test]
    fn split_pv_phrases_handles_punctuation_spaces_and_script_transitions() {
        assert_eq!(split_pv_phrases("夜空"), ("夜空", None));
        assert_eq!(
            split_pv_phrases("光と影、揺れる心"),
            ("光と影、", Some("揺れる心"))
        );
        assert_eq!(
            split_pv_phrases("東京 / MIDNIGHT"),
            ("東京", Some("MIDNIGHT"))
        );
        assert_eq!(
            split_pv_phrases("星が降る夜にsinging"),
            ("星が降る夜に", Some("singing"))
        );
        assert_eq!(
            split_pv_phrases("Dancing under neon lights"),
            ("Dancing under", Some("neon lights"))
        );
    }

    #[test]
    fn watermark_and_particle_detection_follow_japanese_rules() {
        assert!(is_japanese_line("夜に駆ける"));
        assert!(!is_japanese_line("Midnight City"));
        assert_eq!(
            extract_watermark_char("星が降る夜に"),
            Some("星".to_owned())
        );
        assert_eq!(
            extract_watermark_char("  「ひかり」"),
            Some("ひ".to_owned())
        );
        assert_eq!(extract_watermark_char("Neon sky"), Some("N".to_owned()));

        let text = "星が降る夜に君と";
        let ranges = find_japanese_particle_ranges(text);
        let matched: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(matched, vec!["が", "に"]);
        // Leading/repeated kana words are not falsely flagged as flanked particles.
        assert!(find_japanese_particle_ranges("もも").is_empty());
        assert!(find_japanese_particle_ranges("はな").is_empty());
    }

    #[test]
    fn cut_plan_covers_all_six_layouts_and_never_tategaki_on_latin() {
        let mut seen = [false; 6];
        let mark = |seen: &mut [bool; 6], layout: PvLayoutKind| match layout {
            PvLayoutKind::Stamp => seen[0] = true,
            PvLayoutKind::Tategaki => seen[1] = true,
            PvLayoutKind::EditorialSplit => seen[2] = true,
            PvLayoutKind::BracketStage => seen[3] = true,
            PvLayoutKind::DiagonalCut => seen[4] = true,
            PvLayoutKind::TypeWipe => seen[5] = true,
        };

        for idx in 0..48 {
            let plan_verse = build_cut_plan(
                7,
                idx,
                "夜空に溶ける星屑",
                Some(WaveformSectionKind::Verse),
                0.45,
                false,
                1100.0,
                640.0,
                1.0,
            );
            mark(&mut seen, plan_verse.layout);

            let plan_drop = build_cut_plan(
                7,
                idx,
                "弾ける鼓動",
                Some(WaveformSectionKind::Drop),
                0.95,
                true,
                1100.0,
                640.0,
                1.0,
            );
            mark(&mut seen, plan_drop.layout);

            let plan_latin = build_cut_plan(
                7,
                idx,
                "Midnight",
                Some(WaveformSectionKind::Chorus),
                0.65,
                true,
                1100.0,
                640.0,
                1.0,
            );
            assert_ne!(
                plan_latin.layout,
                PvLayoutKind::Tategaki,
                "Tategaki must never be picked for pure Latin text"
            );

            let plan_short = build_cut_plan(
                7,
                idx,
                "夜空に溶ける星屑",
                Some(WaveformSectionKind::Verse),
                0.45,
                false,
                1100.0,
                320.0,
                1.0,
            );
            assert_ne!(
                plan_short.layout,
                PvLayoutKind::Tategaki,
                "Tategaki requires stage_h >= 380.0"
            );
        }

        assert!(
            seen.iter().all(|&v| v),
            "expected all 6 PvLayoutKind layouts to appear, got {seen:?}"
        );
    }

    #[test]
    fn snap_echo_stays_zero_outside_entry_and_in_off_or_reduced_motion() {
        assert_eq!(
            compute_snap_echo_dx(0.02, 0.0, WaveformFxMode::Off, true, false),
            (0.0, 0.0)
        );
        assert_eq!(
            compute_snap_echo_dx(0.02, 1.0, WaveformFxMode::Dynamic, true, true),
            (0.0, 0.0)
        );
        assert_eq!(
            compute_snap_echo_dx(0.02, 1.0, WaveformFxMode::Dynamic, false, false),
            (0.0, 0.0)
        );
        let (dx_entry, alpha_entry) =
            compute_snap_echo_dx(0.01, 0.0, WaveformFxMode::Dynamic, true, false);
        assert!(dx_entry > 2.0 && alpha_entry > 0.0);
        // After 160ms with calm drop_impact, echo snaps cleanly to zero.
        assert_eq!(
            compute_snap_echo_dx(0.20, 0.1, WaveformFxMode::Dynamic, true, false),
            (0.0, 0.0)
        );
    }

    #[test]
    fn hero_entry_offset_y_settles_to_exact_zero_without_beat_bounce() {
        let all_layouts = [
            PvLayoutKind::Stamp,
            PvLayoutKind::Tategaki,
            PvLayoutKind::EditorialSplit,
            PvLayoutKind::BracketStage,
            PvLayoutKind::DiagonalCut,
            PvLayoutKind::TypeWipe,
        ];
        for layout in all_layouts {
            assert_eq!(hero_entry_offset_y(layout, CUT_ANIM_DURATION_S, true), 0.0);
            assert_eq!(hero_entry_offset_y(layout, 1.5, true), 0.0);
            assert_eq!(hero_entry_offset_y(layout, 0.05, false), 0.0);
            assert_eq!(hero_entry_offset_y(layout, f32::NAN, true), 0.0);
        }
        // Entrance is monotonic whole pixels (no vertical overshoot bounce on Stamp).
        let stamp_start = hero_entry_offset_y(PvLayoutKind::Stamp, 0.0, true);
        let stamp_mid = hero_entry_offset_y(PvLayoutKind::Stamp, 0.08, true);
        assert!(stamp_start > 0.0);
        assert!(stamp_mid >= 0.0 && stamp_mid <= stamp_start);
        assert_eq!(stamp_mid.fract(), 0.0);
    }

    const SAMPLE_LINES: [&str; 9] = [
        "閃光",
        "夜空に溶ける星屑",
        "名前のない朝を待った",
        "長い歌詞がどこまでも続いていく夜の果て",
        "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめも",
        "君とDance",
        "Dancing under neon lights",
        "I can't stop thinking about you tonight, baby",
        "ｶﾀｶﾅと e\u{301}t\u{e9} 👩\u{200d}🎤",
    ];

    fn plan_at(text: &str, idx: usize, stage_w: f32, stage_h: f32, user_scale: f32) -> PvCutPlan {
        build_cut_plan(
            7,
            idx,
            text,
            Some(WaveformSectionKind::Chorus),
            0.8,
            true,
            stage_w,
            stage_h,
            user_scale,
        )
    }

    #[test]
    fn reported_1440p_tategaki_cut_now_leads_the_stage() {
        // On a 2560x1440 fullscreen stage this line used to set 名前の at 64px beside
        // ない朝を待った at 22px, about a tenth of the width.
        let line = "名前のない朝を待った";
        assert_eq!(split_pv_phrases(line), ("名前の", Some("ない朝を待った")));
        let plans: Vec<PvCutPlan> = (0..64)
            .map(|idx| {
                build_cut_plan(
                    11,
                    idx,
                    line,
                    Some(WaveformSectionKind::Verse),
                    0.4,
                    false,
                    2560.0,
                    1440.0,
                    1.0,
                )
            })
            .collect();
        let tategaki = plans
            .iter()
            .find(|plan| plan.layout == PvLayoutKind::Tategaki)
            .expect("a short Japanese verse line reaches tategaki");
        assert!(
            tategaki.hero_font_px >= 120.0,
            "column {}px",
            tategaki.hero_font_px
        );
        assert!(
            tategaki.lead_font_px >= 52.0,
            "latter half {}px",
            tategaki.lead_font_px
        );
        let composition_w =
            tategaki.hero_font_px * TATEGAKI_CELL_W_EM + 7.0 * tategaki.lead_font_px;
        assert!(
            composition_w >= 0.2 * 2560.0,
            "composition {composition_w}px wide"
        );
        assert!(3.0 * tategaki.hero_line_h_px <= 1440.0 * TATEGAKI_COLUMN_SHARE);
        assert!(7.0 * tategaki.lead_font_px <= tategaki.tategaki_side_max_w());
        for plan in &plans {
            assert!(
                plan.hero_font_px >= 96.0,
                "{:?} stayed at {}px",
                plan.layout,
                plan.hero_font_px
            );
            assert_eq!(plan.stage.context_font_px, 22.0);
            assert!(plan.stage.stack_gap_px > 14.0);
        }
    }

    #[test]
    fn docked_and_small_stages_keep_the_original_78px_ceiling() {
        // The docked lyric column is never wider than 720px, even on a tall 1440p window.
        for (w, h) in [
            (720.0, 1280.0),
            (720.0, 320.0),
            (420.0, 600.0),
            (1100.0, 680.0),
            (1199.0, 1400.0),
            (2560.0, 699.0),
        ] {
            for text in SAMPLE_LINES {
                for user_scale in [0.75, 1.0, 1.75] {
                    for idx in 0..16 {
                        let plan = plan_at(text, idx, w, h, user_scale);
                        assert!(
                            plan.hero_font_px <= 78.0,
                            "{w}x{h} {text:?} {:?} -> {}px",
                            plan.layout,
                            plan.hero_font_px
                        );
                        assert_eq!(plan.stage.context_font_px, 13.0);
                        assert_eq!(plan.stage.stack_gap_px, 14.0);
                        assert!(plan.measure_px <= 920.0);
                    }
                }
            }
        }
    }

    #[test]
    fn every_planned_size_is_a_fixed_ladder_step() {
        for (w, h) in [
            (420.0, 600.0),
            (720.0, 1280.0),
            (1280.0, 720.0),
            (1600.0, 900.0),
            (1920.0, 1080.0),
            (2264.0, 1440.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
            (f32::NAN, f32::NAN),
            (f32::INFINITY, f32::INFINITY),
            (0.0, 0.0),
        ] {
            for text in SAMPLE_LINES.into_iter().chain([""]) {
                for user_scale in [0.75, 1.0, 1.75, f32::NAN] {
                    for idx in 0..12 {
                        let plan = plan_at(text, idx, w, h, user_scale);
                        for size in [
                            plan.hero_font_px,
                            plan.lead_font_px,
                            plan.secondary_font_px,
                            plan.watermark_font_px,
                            plan.stage.context_font_px,
                        ] {
                            assert!(
                                FONT_LADDER_PX.contains(&size),
                                "{w}x{h} {text:?}: {size}px is off the ladder"
                            );
                        }
                        assert!((22.0..=plan.stage.hero_cap_px).contains(&plan.hero_font_px));
                        assert!(plan.measure_px.is_finite() && plan.hero_line_h_px.is_finite());
                        assert_eq!(
                            plan,
                            plan_at(text, idx, w, h, user_scale),
                            "same cut on the same stage must keep its sizes every frame"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn display_rows_stay_on_one_line_inside_the_measure() {
        // Kanji and kana set in full-width cells, so a row spans exactly cells x font.
        let cells = |s: &str| split_editorial_units(s).len() as f32;
        for (w, h) in [
            (1280.0, 720.0),
            (1600.0, 900.0),
            (1920.0, 1080.0),
            (2264.0, 1440.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
        ] {
            for text in [
                "閃光",
                "夜空に溶ける星屑",
                "名前のない朝を待った",
                "光と影、揺れる心",
                "夜の光を追い越して駆け抜ける今",
                "長い歌詞がどこまでも続いていく夜の果て",
            ] {
                let (a, b) = split_pv_phrases(text);
                for idx in 0..24 {
                    let plan = plan_at(text, idx, w, h, 1.75);
                    if plan.layout == PvLayoutKind::Tategaki {
                        let column = if b.is_some() { a } else { text };
                        assert!(
                            cells(column) * plan.hero_line_h_px <= h * TATEGAKI_COLUMN_SHARE,
                            "{w}x{h} column {column:?} at {}px",
                            plan.hero_font_px
                        );
                        if let Some(b) = b {
                            assert!(
                                cells(b) * plan.lead_font_px <= plan.tategaki_side_max_w(),
                                "{w}x{h} latter half {b:?} at {}px",
                                plan.lead_font_px
                            );
                        }
                        continue;
                    }
                    let pad = |base: f32| 2.0 * spaced(base, plan.em());
                    let hero_rows: Vec<(&str, f32)> = match (plan.layout, b) {
                        (PvLayoutKind::Stamp, Some(b)) => vec![(b, pad(18.0))],
                        (PvLayoutKind::Stamp, None) => vec![(text, pad(18.0))],
                        (PvLayoutKind::EditorialSplit, Some(b)) => vec![(b, 0.0)],
                        (PvLayoutKind::DiagonalCut, Some(b)) => vec![(a, 0.0), (b, 0.0)],
                        (PvLayoutKind::DiagonalCut, None) => match diagonal_split_at(text) {
                            Some(mid) => vec![(&text[..mid], 0.0), (&text[mid..], 0.0)],
                            None => vec![(text, 0.0)],
                        },
                        (PvLayoutKind::BracketStage, _) => vec![(text, pad(24.0))],
                        _ => vec![(text, 0.0)],
                    };
                    for (row, inset) in hero_rows {
                        assert!(
                            cells(row) * plan.hero_font_px + inset <= plan.measure_px,
                            "{w}x{h} {:?} {row:?} at {}px overflows {}px",
                            plan.layout,
                            plan.hero_font_px,
                            plan.measure_px
                        );
                    }
                    if let (PvLayoutKind::Stamp | PvLayoutKind::EditorialSplit, Some(_)) =
                        (plan.layout, b)
                    {
                        assert!(cells(a) * plan.lead_font_px <= plan.measure_px);
                    }
                }
            }
        }
    }

    #[test]
    fn tategaki_needs_room_for_its_whole_column() {
        // Fourteen kana with no phrase break overflow a 420px stage even at the 22px floor.
        let line = "あいうえおかきくけこさしすせ";
        assert_eq!(split_pv_phrases(line), (line, None));
        let layouts_at = |stage_h: f32| {
            (0..64).map(move |idx| {
                build_cut_plan(
                    5,
                    idx,
                    line,
                    Some(WaveformSectionKind::Verse),
                    0.4,
                    false,
                    900.0,
                    stage_h,
                    1.0,
                )
                .layout
            })
        };
        assert!(layouts_at(420.0).all(|layout| layout != PvLayoutKind::Tategaki));
        assert!(layouts_at(900.0).any(|layout| layout == PvLayoutKind::Tategaki));
    }

    #[test]
    fn larger_stages_never_shrink_the_type() {
        let stages = [
            (1280.0, 720.0),
            (1600.0, 900.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
        ];
        for text in SAMPLE_LINES {
            for idx in 0..16 {
                let plans: Vec<PvCutPlan> = stages
                    .iter()
                    .map(|&(w, h)| plan_at(text, idx, w, h, 1.0))
                    .collect();
                for pair in plans.windows(2) {
                    assert_eq!(pair[0].layout, pair[1].layout);
                    assert!(
                        pair[1].hero_font_px >= pair[0].hero_font_px,
                        "{text:?} shrank from {}px to {}px",
                        pair[0].hero_font_px,
                        pair[1].hero_font_px
                    );
                    assert!(pair[1].stage.context_font_px >= pair[0].stage.context_font_px);
                    assert!(pair[1].stage.stack_gap_px >= pair[0].stage.stack_gap_px);
                }
            }
        }
    }

    #[test]
    fn horizon_wave_y_elevates_to_center_during_interlude() {
        assert_eq!(horizon_wave_y(300.0, 560.0, false, 1.0), 560.0);
        assert_eq!(horizon_wave_y(300.0, 560.0, true, 0.0), 560.0);
        assert_eq!(horizon_wave_y(300.0, 560.0, true, 1.0), 300.0);
        assert!((horizon_wave_y(300.0, 560.0, true, 0.5) - 430.0).abs() < 1e-4);
    }
}
