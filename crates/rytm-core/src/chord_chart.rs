use serde::{Deserialize, Serialize};

pub const CHORD_CHART_VERSION: u8 = 1;
pub const MAX_CHORD_CHART_BARS: usize = 1024;
pub const MAX_CHORD_CHART_CHORDS: usize = 2048;
pub const MAX_CHORD_CHART_NOTES: usize = 4096;
pub const MAX_CHORD_CHART_SECTIONS: usize = 64;
pub const DEFAULT_SHEETSAGE_ENDPOINT: &str = "http://127.0.0.1:17862";
pub const DEFAULT_SHEETSAGE_PORT: u16 = 17862;
pub const SHEETSAGE_ENGINE_LABEL: &str = "SheetSage2 (Local)";
pub const SHEETSAGE_LICENSE_LABEL: &str = "CC BY-NC 4.0 (Non-Commercial)";

const MAX_LABEL_CHARS: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChordSegment {
    pub start_ms: u32,
    pub end_ms: u32,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MelodyContourNote {
    pub start_ms: u32,
    pub end_ms: u32,
    pub pitch: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChordSectionSpan {
    pub start_ms: u32,
    pub end_ms: u32,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackChordChart {
    pub version: u8,
    pub duration_ms: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meter_label: Option<String>,
    #[serde(default)]
    pub downbeats_ms: Vec<u32>,
    #[serde(default)]
    pub chords: Vec<ChordSegment>,
    #[serde(default)]
    pub melody: Vec<MelodyContourNote>,
    #[serde(default)]
    pub sections: Vec<ChordSectionSpan>,
}

impl Default for TrackChordChart {
    fn default() -> Self {
        Self {
            version: CHORD_CHART_VERSION,
            duration_ms: 0,
            bpm: None,
            key_label: None,
            meter_label: None,
            downbeats_ms: Vec::new(),
            chords: Vec::new(),
            melody: Vec::new(),
            sections: Vec::new(),
        }
    }
}

impl TrackChordChart {
    pub fn sanitize(&mut self) {
        self.version = CHORD_CHART_VERSION;
        self.bpm = self
            .bpm
            .filter(|bpm| bpm.is_finite() && *bpm >= 20.0 && *bpm <= 400.0);
        self.key_label = self
            .key_label
            .take()
            .map(|k| clamp_label(&k))
            .filter(|k| !k.is_empty());
        self.meter_label = self
            .meter_label
            .take()
            .map(|m| clamp_label(&m))
            .filter(|m| !m.is_empty());

        self.downbeats_ms.sort_unstable();
        self.downbeats_ms.dedup();
        self.downbeats_ms.truncate(MAX_CHORD_CHART_BARS);

        self.chords.retain_mut(|seg| {
            seg.label = clamp_label(&seg.label);
            if seg.label.is_empty() {
                seg.label = "N.C.".to_string();
            }
            seg.end_ms > seg.start_ms
        });
        self.chords.sort_by_key(|seg| (seg.start_ms, seg.end_ms));
        self.chords.truncate(MAX_CHORD_CHART_CHORDS);

        self.melody
            .retain(|note| note.end_ms > note.start_ms && note.pitch <= 127);
        self.melody
            .sort_by_key(|note| (note.start_ms, note.pitch, note.end_ms));
        self.melody.truncate(MAX_CHORD_CHART_NOTES);

        self.sections.retain_mut(|sec| {
            sec.label = clamp_label(&sec.label);
            !sec.label.is_empty() && sec.end_ms > sec.start_ms
        });
        self.sections.sort_by_key(|sec| (sec.start_ms, sec.end_ms));
        self.sections.truncate(MAX_CHORD_CHART_SECTIONS);

        let inferred_end = self
            .downbeats_ms
            .last()
            .copied()
            .into_iter()
            .chain(self.chords.last().map(|c| c.end_ms))
            .chain(self.melody.iter().map(|n| n.end_ms))
            .chain(self.sections.last().map(|s| s.end_ms))
            .max()
            .unwrap_or(0);
        if self.duration_ms < inferred_end {
            self.duration_ms = inferred_end;
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChordChartJobStage {
    Queued,
    CachingAudio,
    StartingEngine,
    Transcribing,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChordChartUpdate {
    pub track_id: String,
    pub stage: ChordChartJobStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<TrackChordChart>,
}

pub const DEFAULT_SHEETSAGE_IDLE_UNLOAD_SECS: u32 = 300;

fn default_sheetsage_idle_unload_secs() -> u32 {
    DEFAULT_SHEETSAGE_IDLE_UNLOAD_SECS
}

fn default_sheetsage_endpoint() -> String {
    DEFAULT_SHEETSAGE_ENDPOINT.to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SheetSageConfig {
    pub enabled: bool,
    #[serde(default = "default_sheetsage_endpoint")]
    pub endpoint: String,
    #[serde(default = "default_true")]
    pub auto_start: bool,
    #[serde(default = "default_true")]
    pub auto_switch_no_lyrics: bool,
    #[serde(default = "default_true")]
    pub prefetch_next: bool,
    pub threads: u8,
    #[serde(default = "default_sheetsage_idle_unload_secs")]
    pub idle_unload_secs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_tier: Option<crate::SheetSageBackendTier>,
}

impl Default for SheetSageConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: default_sheetsage_endpoint(),
            auto_start: true,
            auto_switch_no_lyrics: true,
            prefetch_next: true,
            threads: 0,
            idle_unload_secs: default_sheetsage_idle_unload_secs(),
            preferred_tier: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SheetSageStatus {
    pub installed: bool,
    pub running: bool,
    pub busy: bool,
    pub managed_by_app: bool,
    pub endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    pub engine_label: String,
    pub license: String,
    pub install_hint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChordChartBarChord {
    pub start_ms: u32,
    pub end_ms: u32,
    pub label: String,
    pub starts_in_bar: bool,
    pub offset_ratio: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChordChartBarNote {
    pub start_ms: u32,
    pub end_ms: u32,
    pub pitch: u8,
    pub x0_ratio: f32,
    pub x1_ratio: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChordChartBarView {
    pub bar_index: usize,
    pub start_ms: u32,
    pub end_ms: u32,
    pub chords: Vec<ChordChartBarChord>,
    pub notes: Vec<ChordChartBarNote>,
    pub dense: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChordChartLineView {
    pub line_index: usize,
    pub section_label: String,
    pub start_ms: u32,
    pub end_ms: u32,
    pub pitch_min: u8,
    pub pitch_max: u8,
    pub bars: Vec<ChordChartBarView>,
}

fn clamp_label(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn diatonic_bass(root: &str, interval: &str) -> Option<String> {
    const LETTERS: [char; 7] = ['C', 'D', 'E', 'F', 'G', 'A', 'B'];
    const NATURAL: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
    let root_letter = LETTERS
        .iter()
        .position(|&letter| root.starts_with(letter))?;
    let root_acc = match &root[1..] {
        "bb" | "♭♭" => -2,
        "b" | "♭" => -1,
        "" => 0,
        "#" | "♯" => 1,
        "##" | "♯♯" => 2,
        _ => return None,
    };
    let digits = interval.trim_start_matches(['b', '#']);
    let degree = digits.parse::<usize>().ok()?;
    if !(1..=13).contains(&degree) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let degree_acc = interval[..interval.len() - digits.len()]
        .bytes()
        .fold(0, |acc, byte| {
            (acc + if byte == b'b' { -1 } else { 1 }) % 12
        });
    let target_letter = (root_letter + degree - 1) % 7;
    let target_pc =
        (NATURAL[root_letter] + root_acc + NATURAL[(degree - 1) % 7] + degree_acc).rem_euclid(12);
    let accidental = match (target_pc - NATURAL[target_letter] + 6).rem_euclid(12) - 6 {
        -2 => "♭♭",
        -1 => "♭",
        0 => "",
        1 => "♯",
        2 => "♯♯",
        _ => return None,
    };
    Some(format!("{}{accidental}", LETTERS[target_letter]))
}

pub fn format_sheetsage_chord_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "N" || trimmed == "X" || trimmed == "N.C." {
        return "N.C.".to_string();
    }
    let (root_part, bass_part) = match trimmed.split_once('/') {
        Some((left, right)) => (left, Some(right)),
        None => (trimmed, None),
    };
    let (root, qual) = match root_part.split_once(':') {
        Some((r, q)) => (r, q),
        None => {
            if bass_part.is_none()
                && !root_part.contains(':')
                && (root_part.contains('♭') || root_part.contains('♯'))
            {
                return root_part.to_string();
            }
            (root_part, "maj")
        }
    };
    let q_mapped = match qual {
        "maj" => "",
        "min" => "m",
        "7" => "7",
        "maj7" => "M7",
        "min7" => "m7",
        "dim" => "dim",
        "dim7" => "dim7",
        "hdim7" => "m7♭5",
        "aug" => "aug",
        "sus4" => "sus4",
        "sus2" => "sus2",
        "maj6" => "6",
        "min6" => "m6",
        "9" => "9",
        "maj9" => "M9",
        "min9" => "m9",
        "minmaj7" => "mM7",
        "11" => "11",
        "13" => "13",
        "sus4(b7)" => "7sus4",
        "sus4(b7,9)" => "9sus4",
        "sus2(b7)" => "7sus2",
        other => other,
    };
    let q_display = if q_mapped.contains('♭') || q_mapped.contains('♯') {
        q_mapped.to_string()
    } else {
        let mut s = String::with_capacity(q_mapped.len());
        let chars: Vec<char> = q_mapped.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let ch = chars[i];
            if (ch == 'b' || ch == '#') && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()) {
                s.push(if ch == 'b' { '♭' } else { '♯' });
            } else {
                s.push(ch);
            }
            i += 1;
        }
        s
    };
    let bass = bass_part
        .map(|interval| {
            format!(
                "/{}",
                diatonic_bass(root, interval).as_deref().unwrap_or(interval)
            )
        })
        .unwrap_or_default();
    let root_display = root.replace('b', "♭").replace('#', "♯");
    format!("{root_display}{q_display}{bass}")
}

pub fn format_sheetsage_key_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let normalized = trimmed.replace(':', " ");
    let mut parts = normalized.split_whitespace();
    let Some(root) = parts.next() else {
        return String::new();
    };
    let root_disp = root.replace('b', "♭").replace('#', "♯");
    let Some(mode) = parts.next() else {
        return root_disp;
    };
    let mode_lower = mode.to_ascii_lowercase();
    let mode_disp = match mode_lower.as_str() {
        "maj" | "major" => "major",
        "min" | "minor" => "minor",
        other => other,
    };
    format!("{root_disp} {mode_disp}")
}

pub fn localize_chord_section_label(raw: &str, ja: bool) -> String {
    let key = raw.trim().to_ascii_lowercase();
    if ja {
        match key.as_str() {
            "intro" => "イントロ".to_string(),
            "verse" => "Aメロ".to_string(),
            "prechorus" | "pre-chorus" => "Bメロ".to_string(),
            "chorus" => "サビ".to_string(),
            "bridge" => "ブリッジ".to_string(),
            "interlude" | "inst" | "instrumental" => "間奏".to_string(),
            "solo" => "ソロ".to_string(),
            "outro" => "アウトロ".to_string(),
            "end" => "エンド".to_string(),
            _ => raw.trim().to_string(),
        }
    } else {
        match key.as_str() {
            "intro" => "Intro".to_string(),
            "verse" => "Verse".to_string(),
            "prechorus" | "pre-chorus" => "Pre-Chorus".to_string(),
            "chorus" => "Chorus".to_string(),
            "bridge" => "Bridge".to_string(),
            "interlude" | "inst" | "instrumental" => "Interlude".to_string(),
            "solo" => "Solo".to_string(),
            "outro" => "Outro".to_string(),
            "end" => "End".to_string(),
            _ => raw.trim().to_string(),
        }
    }
}

pub fn layout_chord_chart_lines(chart: &TrackChordChart, ja: bool) -> Vec<ChordChartLineView> {
    if chart.downbeats_ms.is_empty() {
        return Vec::new();
    }
    let mut bars: Vec<(usize, u32, u32)> = Vec::with_capacity(chart.downbeats_ms.len());
    for (idx, &start_ms) in chart.downbeats_ms.iter().enumerate() {
        let end_ms = if idx + 1 < chart.downbeats_ms.len() {
            chart.downbeats_ms[idx + 1]
        } else {
            let fallback_len = idx
                .checked_sub(1)
                .map(|prev| start_ms.saturating_sub(chart.downbeats_ms[prev]))
                .filter(|&len| len > 0)
                .unwrap_or(2_000);
            let candidate = start_ms.saturating_add(fallback_len);
            if chart.duration_ms > start_ms {
                chart.duration_ms.min(candidate)
            } else {
                candidate
            }
        };
        if end_ms > start_ms {
            bars.push((idx, start_ms, end_ms));
        }
    }
    if bars.is_empty() {
        return Vec::new();
    }

    let bars_sorted = bars.is_sorted_by_key(|b| b.1);
    let sections_sorted = chart.sections.is_sorted_by_key(|s| s.start_ms);
    let melody_sorted = chart.melody.is_sorted_by_key(|n| n.start_ms);
    let chords_sorted = chart.chords.is_sorted_by_key(|c| c.start_ms);

    struct BarGroup {
        section_idx: Option<usize>,
        section_label: String,
        bars: Vec<(usize, u32, u32)>,
    }

    let mut sec_cursor = 0usize;
    let mut groups: Vec<BarGroup> = Vec::new();
    for bar in bars {
        let q = bar.1.saturating_add(50);
        let sec_idx = if bars_sorted && sections_sorted {
            while sec_cursor < chart.sections.len() && chart.sections[sec_cursor].end_ms <= q {
                sec_cursor += 1;
            }
            chart
                .sections
                .get(sec_cursor)
                .filter(|sec| sec.start_ms <= q)
                .map(|_| sec_cursor)
        } else if sections_sorted {
            let upper = chart.sections.partition_point(|sec| sec.start_ms <= q);
            chart.sections[..upper]
                .iter()
                .position(|sec| q < sec.end_ms)
        } else {
            chart
                .sections
                .iter()
                .position(|sec| sec.start_ms <= q && q < sec.end_ms)
        };
        let new_sec =
            sec_idx.is_some() && groups.last().is_none_or(|prev| prev.section_idx != sec_idx);
        if groups.is_empty() || groups.last().is_some_and(|g| g.bars.len() >= 4) || new_sec {
            let label = if new_sec {
                sec_idx
                    .and_then(|i| chart.sections.get(i))
                    .map(|s| localize_chord_section_label(&s.label, ja))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            groups.push(BarGroup {
                section_idx: sec_idx,
                section_label: label,
                bars: Vec::new(),
            });
        }
        if let Some(group) = groups.last_mut() {
            group.bars.push(bar);
        }
    }

    let mut melody_cursor = 0usize;
    let mut chord_cursor = 0usize;
    let mut out = Vec::with_capacity(groups.len());
    for (
        line_index,
        BarGroup {
            section_label,
            bars: group_bars,
            ..
        },
    ) in groups.into_iter().enumerate()
    {
        let line_start = group_bars[0].1;
        let line_end = group_bars[group_bars.len() - 1].2;
        let mut p_min = u8::MAX;
        let mut p_max = 0u8;
        let mut line_notes = Vec::new();
        if melody_sorted {
            let start_idx = if bars_sorted {
                while melody_cursor < chart.melody.len()
                    && chart.melody[melody_cursor].end_ms <= line_start
                {
                    melody_cursor += 1;
                }
                melody_cursor
            } else {
                0
            };
            let upper =
                start_idx + chart.melody[start_idx..].partition_point(|n| n.start_ms < line_end);
            for note in &chart.melody[start_idx..upper] {
                if note.end_ms > line_start {
                    p_min = p_min.min(note.pitch);
                    p_max = p_max.max(note.pitch);
                    line_notes.push(note);
                }
            }
        } else {
            for note in &chart.melody {
                if note.end_ms > line_start && note.start_ms < line_end {
                    p_min = p_min.min(note.pitch);
                    p_max = p_max.max(note.pitch);
                    line_notes.push(note);
                }
            }
        }
        let (pitch_min, pitch_max) = if p_min <= p_max {
            (p_min.saturating_sub(1), p_max.saturating_add(1).min(127))
        } else {
            (60, 72)
        };

        let mut bar_note_cursor = 0usize;
        let mut bar_views = Vec::with_capacity(group_bars.len());
        for (bar_index, start_ms, end_ms) in group_bars {
            let len = end_ms.saturating_sub(start_ms).max(1) as f32;
            let lead_tol = (len * 0.08) as u32;
            let lo = start_ms.saturating_add(20);
            let hi = end_ms.saturating_sub(20);
            let mut chords = Vec::new();
            let mut matched = 0usize;
            let mut push_chord = |seg: &ChordSegment| {
                let k = matched;
                matched += 1;
                let starts_in_bar = seg.start_ms.saturating_add(lead_tol) >= start_ms;
                if !starts_in_bar && k > 0 {
                    return;
                }
                let offset_ratio = if starts_in_bar {
                    (seg.start_ms.saturating_sub(start_ms) as f32 / len).clamp(0.0, 0.92)
                } else {
                    0.0
                };
                chords.push(ChordChartBarChord {
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    label: seg.label.clone(),
                    starts_in_bar,
                    offset_ratio,
                });
            };
            if chords_sorted {
                let start_idx = if bars_sorted {
                    while chord_cursor < chart.chords.len()
                        && chart.chords[chord_cursor].end_ms <= lo
                    {
                        chord_cursor += 1;
                    }
                    chord_cursor
                } else {
                    0
                };
                let upper =
                    start_idx + chart.chords[start_idx..].partition_point(|c| c.start_ms < hi);
                for seg in &chart.chords[start_idx..upper] {
                    if seg.end_ms > lo {
                        push_chord(seg);
                    }
                }
            } else {
                for seg in &chart.chords {
                    if seg.end_ms > lo && seg.start_ms < hi {
                        push_chord(seg);
                    }
                }
            }

            let mut notes = Vec::new();
            let mut push_note = |n: &MelodyContourNote| {
                let x0 = (n.start_ms.saturating_sub(start_ms) as f32 / len).clamp(0.0, 1.0);
                let x1 = (n.end_ms.saturating_sub(start_ms) as f32 / len).clamp(x0, 1.0);
                notes.push(ChordChartBarNote {
                    start_ms: n.start_ms,
                    end_ms: n.end_ms,
                    pitch: n.pitch,
                    x0_ratio: x0,
                    x1_ratio: x1,
                });
            };
            if melody_sorted {
                let start_idx = if bars_sorted {
                    while bar_note_cursor < line_notes.len()
                        && line_notes[bar_note_cursor].end_ms <= start_ms
                    {
                        bar_note_cursor += 1;
                    }
                    bar_note_cursor
                } else {
                    0
                };
                let upper =
                    start_idx + line_notes[start_idx..].partition_point(|n| n.start_ms < end_ms);
                for n in &line_notes[start_idx..upper] {
                    if n.end_ms > start_ms {
                        push_note(n);
                    }
                }
            } else {
                for n in &line_notes {
                    if n.end_ms > start_ms && n.start_ms < end_ms {
                        push_note(n);
                    }
                }
            }

            let dense = chords.len() >= 3
                || chords
                    .iter()
                    .map(|c| c.label.chars().count())
                    .sum::<usize>()
                    > 14;
            bar_views.push(ChordChartBarView {
                bar_index,
                start_ms,
                end_ms,
                chords,
                notes,
                dense,
            });
        }

        out.push(ChordChartLineView {
            line_index,
            section_label,
            start_ms: line_start,
            end_ms: line_end,
            pitch_min,
            pitch_max,
            bars: bar_views,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sheetsage_harte_chord_labels() {
        assert_eq!(format_sheetsage_chord_label("N"), "N.C.");
        assert_eq!(format_sheetsage_chord_label("X"), "N.C.");
        assert_eq!(format_sheetsage_chord_label(""), "N.C.");
        assert_eq!(format_sheetsage_chord_label("D:sus4(b7)"), "D7sus4");
        assert_eq!(format_sheetsage_chord_label("D:sus4(b7,9)"), "D9sus4");
        assert_eq!(format_sheetsage_chord_label("G:7/3"), "G7/B");
        assert_eq!(format_sheetsage_chord_label("Ab:maj7"), "A♭M7");
        assert_eq!(format_sheetsage_chord_label("C:hdim7"), "Cm7♭5");
        assert_eq!(format_sheetsage_chord_label("F#:min7"), "F♯m7");
        assert_eq!(format_sheetsage_chord_label("Bb:maj/3"), "B♭/D");
        assert_eq!(format_sheetsage_chord_label("Eb:maj7/5"), "E♭M7/B♭");
    }

    #[test]
    fn spells_diatonic_slash_bass() {
        for (raw, expected) in [
            ("C#:min/5", "C♯m/G♯"),
            ("E:maj/3", "E/G♯"),
            ("B:7/3", "B7/D♯"),
            ("F#:maj/3", "F♯/A♯"),
            ("Eb:7/b7", "E♭7/D♭"),
            ("Gb:maj/5", "G♭/D♭"),
            ("G:7/3", "G7/B"),
            ("Bb:maj/3", "B♭/D"),
            ("Eb:maj7/5", "E♭M7/B♭"),
            ("C:dim7/bb7", "Cdim7/B♭♭"),
            ("C:maj/9", "C/D"),
            ("C:maj/b9", "C/D♭"),
            ("C#:maj/#9", "C♯/D♯♯"),
        ] {
            assert_eq!(format_sheetsage_chord_label(raw), expected, "{raw}");
        }
    }

    #[test]
    fn formats_sheetsage_key_labels() {
        assert_eq!(format_sheetsage_key_label("Eb:maj"), "E♭ major");
        assert_eq!(format_sheetsage_key_label("Eb:major"), "E♭ major");
        assert_eq!(format_sheetsage_key_label("Eb major"), "E♭ major");
        assert_eq!(format_sheetsage_key_label("C#:min"), "C♯ minor");
    }

    #[test]
    fn layouts_four_bar_lines_and_breaks_on_sections() {
        let mut chart = TrackChordChart {
            version: 1,
            duration_ms: 12_000,
            bpm: Some(120.0),
            key_label: Some("E♭ major".into()),
            meter_label: Some("4/4".into()),
            downbeats_ms: vec![0, 2_000, 4_000, 6_000, 8_000, 10_000],
            chords: vec![
                ChordSegment {
                    start_ms: 0,
                    end_ms: 3_000,
                    label: "E♭M7".into(),
                },
                ChordSegment {
                    start_ms: 3_000,
                    end_ms: 4_000,
                    label: "Fm7".into(),
                },
                ChordSegment {
                    start_ms: 4_000,
                    end_ms: 8_000,
                    label: "B♭7".into(),
                },
                ChordSegment {
                    start_ms: 8_000,
                    end_ms: 12_000,
                    label: "Cm7".into(),
                },
            ],
            melody: vec![
                MelodyContourNote {
                    start_ms: 100,
                    end_ms: 900,
                    pitch: 63,
                },
                MelodyContourNote {
                    start_ms: 2_500,
                    end_ms: 3_500,
                    pitch: 70,
                },
            ],
            sections: vec![
                ChordSectionSpan {
                    start_ms: 0,
                    end_ms: 4_000,
                    label: "intro".into(),
                },
                ChordSectionSpan {
                    start_ms: 4_000,
                    end_ms: 12_000,
                    label: "verse".into(),
                },
            ],
        };
        chart.sanitize();
        let lines = layout_chord_chart_lines(&chart, true);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].section_label, "イントロ");
        assert_eq!(lines[0].bars.len(), 2);
        assert_eq!(lines[0].pitch_min, 62);
        assert_eq!(lines[0].pitch_max, 71);
        assert!(!lines[0].bars[1].chords[0].starts_in_bar);
        assert_eq!(lines[0].bars[1].chords[0].label, "E♭M7");
        assert!(lines[0].bars[1].chords[1].starts_in_bar);
        assert_eq!(lines[1].section_label, "Aメロ");
        assert_eq!(lines[1].bars.len(), 4);
    }

    fn naive_layout_reference(chart: &TrackChordChart, ja: bool) -> Vec<ChordChartLineView> {
        if chart.downbeats_ms.is_empty() {
            return Vec::new();
        }
        let mut bars: Vec<(usize, u32, u32)> = Vec::with_capacity(chart.downbeats_ms.len());
        for (idx, &start_ms) in chart.downbeats_ms.iter().enumerate() {
            let end_ms = if idx + 1 < chart.downbeats_ms.len() {
                chart.downbeats_ms[idx + 1]
            } else {
                let fallback_len = idx
                    .checked_sub(1)
                    .map(|prev| start_ms.saturating_sub(chart.downbeats_ms[prev]))
                    .filter(|&len| len > 0)
                    .unwrap_or(2_000);
                let candidate = start_ms.saturating_add(fallback_len);
                if chart.duration_ms > start_ms {
                    chart.duration_ms.min(candidate)
                } else {
                    candidate
                }
            };
            if end_ms > start_ms {
                bars.push((idx, start_ms, end_ms));
            }
        }
        if bars.is_empty() {
            return Vec::new();
        }
        let sec_at = |t_ms: u32| -> Option<usize> {
            chart.sections.iter().position(|sec| {
                sec.start_ms <= t_ms.saturating_add(50) && t_ms.saturating_add(50) < sec.end_ms
            })
        };
        type NaiveBarGroup = (Option<usize>, String, Vec<(usize, u32, u32)>);
        let mut groups: Vec<NaiveBarGroup> = Vec::new();
        for bar in bars {
            let sec_idx = sec_at(bar.1);
            let new_sec = sec_idx.is_some() && groups.last().is_none_or(|prev| prev.0 != sec_idx);
            if groups.is_empty() || groups.last().is_some_and(|g| g.2.len() >= 4) || new_sec {
                let label = if new_sec {
                    sec_idx
                        .and_then(|i| chart.sections.get(i))
                        .map(|s| localize_chord_section_label(&s.label, ja))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                groups.push((sec_idx, label, Vec::new()));
            }
            groups.last_mut().unwrap().2.push(bar);
        }
        let mut out = Vec::with_capacity(groups.len());
        for (line_index, (_, section_label, group_bars)) in groups.into_iter().enumerate() {
            let line_start = group_bars[0].1;
            let line_end = group_bars[group_bars.len() - 1].2;
            let mut p_min = u8::MAX;
            let mut p_max = 0u8;
            let mut line_notes = Vec::new();
            for note in &chart.melody {
                if note.end_ms > line_start && note.start_ms < line_end {
                    p_min = p_min.min(note.pitch);
                    p_max = p_max.max(note.pitch);
                    line_notes.push(note);
                }
            }
            let (pitch_min, pitch_max) = if p_min <= p_max {
                (p_min.saturating_sub(1), p_max.saturating_add(1).min(127))
            } else {
                (60, 72)
            };
            let mut bar_views = Vec::with_capacity(group_bars.len());
            for (bar_index, start_ms, end_ms) in group_bars {
                let len = end_ms.saturating_sub(start_ms).max(1) as f32;
                let lead_tol = (len * 0.08) as u32;
                let mut chords = Vec::new();
                for (k, seg) in chart
                    .chords
                    .iter()
                    .filter(|c| {
                        c.end_ms > start_ms.saturating_add(20)
                            && c.start_ms < end_ms.saturating_sub(20)
                    })
                    .enumerate()
                {
                    let starts_in_bar = seg.start_ms.saturating_add(lead_tol) >= start_ms;
                    if !starts_in_bar && k > 0 {
                        continue;
                    }
                    let offset_ratio = if starts_in_bar {
                        (seg.start_ms.saturating_sub(start_ms) as f32 / len).clamp(0.0, 0.92)
                    } else {
                        0.0
                    };
                    chords.push(ChordChartBarChord {
                        start_ms: seg.start_ms,
                        end_ms: seg.end_ms,
                        label: seg.label.clone(),
                        starts_in_bar,
                        offset_ratio,
                    });
                }
                let notes: Vec<ChordChartBarNote> = line_notes
                    .iter()
                    .filter(|n| n.end_ms > start_ms && n.start_ms < end_ms)
                    .map(|n| {
                        let x0 = (n.start_ms.saturating_sub(start_ms) as f32 / len).clamp(0.0, 1.0);
                        let x1 = (n.end_ms.saturating_sub(start_ms) as f32 / len).clamp(x0, 1.0);
                        ChordChartBarNote {
                            start_ms: n.start_ms,
                            end_ms: n.end_ms,
                            pitch: n.pitch,
                            x0_ratio: x0,
                            x1_ratio: x1,
                        }
                    })
                    .collect();
                let dense = chords.len() >= 3
                    || chords
                        .iter()
                        .map(|c| c.label.chars().count())
                        .sum::<usize>()
                        > 14;
                bar_views.push(ChordChartBarView {
                    bar_index,
                    start_ms,
                    end_ms,
                    chords,
                    notes,
                    dense,
                });
            }
            out.push(ChordChartLineView {
                line_index,
                section_label,
                start_ms: line_start,
                end_ms: line_end,
                pitch_min,
                pitch_max,
                bars: bar_views,
            });
        }
        out
    }

    #[test]
    fn multi_hundred_bar_layout_with_overlaps_matches_naive_scan_identically() {
        let bar_count = 400u32;
        let bar_ms = 1_800u32;
        let downbeats_ms: Vec<u32> = (0..bar_count).map(|b| b * bar_ms).collect();
        let duration_ms = bar_count * bar_ms;

        let mut chords = Vec::new();
        for b in 0..bar_count {
            let start = b * bar_ms;
            if b % 17 == 0 {
                chords.push(ChordSegment {
                    start_ms: start,
                    end_ms: (start + bar_ms * 6).min(duration_ms),
                    label: "Cm11/G".into(),
                });
            }
            chords.push(ChordSegment {
                start_ms: start.saturating_sub(if b > 0 && b % 5 == 0 { 90 } else { 0 }),
                end_ms: start + bar_ms / 2 + 120,
                label: format!("F♯m7♭5_{}", b % 8),
            });
            chords.push(ChordSegment {
                start_ms: start + bar_ms / 2,
                end_ms: (start + bar_ms + 300).min(duration_ms),
                label: "B7".into(),
            });
        }

        let mut melody = Vec::new();
        for i in 0..1_200u32 {
            let start = i * 580;
            if start >= duration_ms {
                break;
            }
            let span = if i % 19 == 0 { 5_400 } else { 420 };
            melody.push(MelodyContourNote {
                start_ms: start,
                end_ms: (start + span).min(duration_ms),
                pitch: 52 + (i % 28) as u8,
            });
        }

        let section_names = ["intro", "verse", "pre-chorus", "chorus", "bridge", "outro"];
        let mut sections = Vec::new();
        for s in 0..16u32 {
            let start = s * 24 * bar_ms;
            if start >= duration_ms {
                break;
            }
            let end = (start + 26 * bar_ms).min(duration_ms);
            sections.push(ChordSectionSpan {
                start_ms: start,
                end_ms: end,
                label: section_names[(s as usize) % section_names.len()].into(),
            });
        }

        let mut unsorted = TrackChordChart {
            version: CHORD_CHART_VERSION,
            duration_ms,
            bpm: Some(133.0),
            key_label: Some("E minor".into()),
            meter_label: Some("4/4".into()),
            downbeats_ms,
            chords,
            melody,
            sections,
        };
        unsorted.chords.reverse();
        unsorted.melody.reverse();
        unsorted.sections.reverse();
        assert_eq!(
            layout_chord_chart_lines(&unsorted, false),
            naive_layout_reference(&unsorted, false)
        );

        let mut sorted = unsorted;
        sorted.sanitize();
        assert!(sorted.downbeats_ms.len() >= 400);
        for ja in [false, true] {
            assert_eq!(
                layout_chord_chart_lines(&sorted, ja),
                naive_layout_reference(&sorted, ja)
            );
        }
    }
}
