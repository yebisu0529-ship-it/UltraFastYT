use std::{borrow::Cow, collections::HashMap, ops::Range, sync::Arc};

use rytm_core::{
    LyricsBundle, TrackWaveformMap, WAVEFORM_VERSION, WaveformSection, WaveformSectionKind,
};

use super::refrain;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricHooks {
    groups: Vec<Repeat>,
    times: Arc<[u64]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Repeat {
    starts: Vec<u64>,
    lines: usize,
    common_lines: usize,
    span_ms: u64,
}

struct Line {
    at: u64,
    key: String,
}

fn matching_phrase(lines: &[Line], a: usize, b: usize) -> (usize, u64) {
    let mut n = 0;
    let mut span = 0;
    for k in 0..(b - a).min(lines.len() - b).min(16) {
        let x = &lines[a + k];
        let y = &lines[b + k];
        let elapsed = x.at - lines[a].at;
        if x.key != y.key || elapsed > 34_000 || elapsed.abs_diff(y.at - lines[b].at) > 1_800 {
            break;
        }
        if k > 0 && x.at - lines[a + k - 1].at > 11_000 {
            break;
        }
        n += 1;
        span = elapsed;
    }
    (n, span)
}

impl LyricHooks {
    pub fn from_lyrics(lyrics: &LyricsBundle, offset_ms: i64) -> Self {
        if !lyrics.synced {
            return Self::default();
        }
        let offset = -offset_ms.clamp(-30_000, 30_000);
        let mut lines: Vec<_> = lyrics
            .lines
            .iter()
            .take(1_000)
            .filter_map(|l| {
                let key: String = l
                    .text
                    .chars()
                    .take(500)
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect();
                (!key.is_empty()).then(|| Line {
                    at: l.time_ms.saturating_add_signed(offset),
                    key,
                })
            })
            .collect();
        lines.sort_by_key(|l| l.at);
        lines.dedup_by_key(|l| l.at);
        let mut index = HashMap::<(&str, &str), Vec<usize>>::new();
        for (i, pair) in lines.windows(2).enumerate() {
            if pair[0].key == pair[1].key || pair[0].at.abs_diff(pair[1].at) > 11_000 {
                continue;
            }
            let hits = index.entry((&pair[0].key, &pair[1].key)).or_default();
            if hits.len() <= 8 {
                hits.push(i);
            }
        }
        let mut groups = Vec::new();
        for hits in index.into_values().filter(|h| (2..=8).contains(&h.len())) {
            for (pos, &a) in hits.iter().enumerate() {
                let mut starts = vec![lines[a].at];
                let mut longest = (0, 0);
                let mut common_lines = usize::MAX;
                for &b in &hits[pos + 1..] {
                    if lines[b].at - lines[a].at < 15_000 {
                        continue;
                    }
                    let (n, span) = matching_phrase(&lines, a, b);
                    if n >= 3
                        && span >= 5_000
                        && lines[a..a + n]
                            .iter()
                            .any(|l| l.key != lines[a].key && l.key != lines[a + 1].key)
                        && lines[a..a + n]
                            .iter()
                            .map(|l| l.key.chars().count())
                            .sum::<usize>()
                            >= 12
                    {
                        longest = longest.max((n, span));
                        common_lines = common_lines.min(n);
                        starts.push(lines[b].at);
                    }
                }
                if longest.0 == 0 {
                    continue;
                }
                if starts.len() == 2 && hits.len() == 3 {
                    for &other in &hits {
                        if !starts.contains(&lines[other].at)
                            && matching_phrase(&lines, a.min(other), a.max(other)).0 >= 2
                        {
                            common_lines = 2;
                            starts.push(lines[other].at);
                            starts.sort_unstable();
                        }
                    }
                }
                if starts.len() > 5 || starts.windows(2).any(|p| p[1] - p[0] < 12_000) {
                    continue;
                }
                groups.push(Repeat {
                    starts,
                    lines: longest.0,
                    common_lines,
                    span_ms: longest.1,
                });
            }
        }
        groups.sort_by(|a, b| {
            a.starts
                .cmp(&b.starts)
                .then(b.lines.cmp(&a.lines))
                .then(b.span_ms.cmp(&a.span_ms))
        });
        groups.dedup_by(|a, b| a.starts == b.starts);
        groups.sort_by_key(|g| std::cmp::Reverse(g.lines));
        let mut phrases: Vec<Repeat> = Vec::new();
        for group in groups {
            let suffix = phrases.iter().any(|head| {
                if head.lines <= group.lines || head.span_ms <= group.span_ms {
                    return false;
                }
                let mut offsets = group.starts.iter().filter_map(|&start| {
                    head.starts
                        .iter()
                        .copied()
                        .find(|&begin| begin < start && start - begin <= head.span_ms)
                        .map(|begin| start - begin)
                });
                let Some(first) = offsets.next() else {
                    return false;
                };
                let overlap = offsets.filter(|o| o.abs_diff(first) < 1_800).count() + 1;
                overlap >= 2
                    && (overlap == group.starts.len()
                        || (overlap + 1 == group.starts.len() && group.starts[0] < head.starts[0]))
            });
            if !suffix {
                phrases.push(group);
            }
        }
        Self {
            groups: phrases,
            times: lines.iter().map(|l| l.at).collect(),
        }
    }

    pub fn apply(&self, map: &mut TrackWaveformMap) {
        if self.groups.is_empty()
            || map.version != WAVEFORM_VERSION
            || map.duration_ms < 30_000
            || self
                .times
                .last()
                .is_some_and(|&at| at > map.duration_ms.saturating_add(3_000))
        {
            return;
        }
        let detected: Vec<_> = map
            .sections
            .iter()
            .filter(|s| s.kind == WaveformSectionKind::Chorus)
            .map(|s| s.start_ms..s.end_ms)
            .collect();
        let Some((group, _)) = self
            .groups
            .iter()
            .map(|g| g.align_to_audio(&self.times, &detected))
            .filter_map(|g| g.score(&detected, map.duration_ms).map(|score| (g, score)))
            .max_by_key(|(_, score)| *score)
        else {
            return;
        };
        let mut starts = group.starts.clone();
        let near = |ms: u64| {
            group
                .starts
                .iter()
                .any(|&start| start.abs_diff(ms) <= 10_000)
        };
        if detected.iter().filter(|r| near(r.start)).count() >= 2 {
            for hit in &detected {
                if starts.iter().all(|p| p.abs_diff(hit.start) >= 16_000) {
                    starts.push(hit.start);
                }
            }
            starts.sort_unstable();
        }
        let mut spans = Vec::new();
        for (i, &start) in starts.iter().enumerate() {
            let limit = starts.get(i + 1).copied().unwrap_or(map.duration_ms);
            let mut end = start.saturating_add((group.span_ms + 3_000).clamp(9_000, 35_000));
            if let Some(hit) = detected.iter().find(|r| r.start.abs_diff(start) <= 10_000) {
                end = end.max(hit.end.min(start.saturating_add(35_000)));
            }
            spans.push(start..end.min(limit));
        }
        if map.sections.is_empty() {
            map.sections.push(WaveformSection {
                start_ms: 0,
                end_ms: map.duration_ms,
                kind: WaveformSectionKind::Verse,
                intensity: 0,
            });
        }
        refrain::mark(map, &spans);
    }
}

impl Repeat {
    fn align_to_audio<'a>(&'a self, times: &[u64], detected: &[Range<u64>]) -> Cow<'a, Self> {
        if self.common_lines < 4 || detected.len() < self.starts.len() {
            return Cow::Borrowed(self);
        }
        let indices: Vec<_> = self
            .starts
            .iter()
            .map(|start| times.partition_point(|t| t < start))
            .collect();
        let error = |line: usize| {
            indices.iter().try_fold(0, |sum, &index| {
                let at = *times.get(index + line)?;
                let delta = detected.iter().map(|hit| hit.start.abs_diff(at)).min()?;
                (delta <= 1_000).then_some(sum + delta)
            })
        };
        let best = (0..=self.common_lines - 3)
            .filter_map(|line| Some((error(line)?, line)))
            .min();
        let Some((_, line)) = best.filter(|&(_, line)| line > 0) else {
            return Cow::Borrowed(self);
        };
        let starts: Vec<_> = indices.iter().map(|&index| times[index + line]).collect();
        let skipped = starts[0] - self.starts[0];
        Cow::Owned(Self {
            starts,
            lines: self.lines - line,
            common_lines: self.common_lines - line,
            span_ms: self.span_ms.saturating_sub(skipped),
        })
    }

    fn score(&self, detected: &[Range<u64>], duration: u64) -> Option<i32> {
        if self.starts.last()?.saturating_add(5_000) > duration {
            return None;
        }
        let mut matches = 0;
        let mut proximity = 0;
        for &start in &self.starts {
            if let Some(delta) = detected.iter().map(|s| s.start.abs_diff(start)).min()
                && delta <= 10_000
            {
                matches += 1;
                proximity += 10 - (delta / 1_000) as i32;
            }
        }
        let count = self.starts.len() as i32;
        if matches < 2
            && !(count >= 3 && self.lines >= 5)
            && !(detected.is_empty() && self.lines >= 4 && self.span_ms >= 7_000)
        {
            return None;
        }
        let first = self.starts[0];
        let middle = (duration / 7..=duration / 2).contains(&first);
        Some(
            15 * matches
                + proximity
                + 22 * (count - 2)
                + self.lines.min(9) as i32 * 2
                + 8 * i32::from(middle),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_core::LyricLine;

    fn fixture(starts: &[u64], words: &[&str]) -> LyricsBundle {
        let mut lines = Vec::new();
        for &start in starts {
            for (n, &word) in words.iter().enumerate() {
                lines.push(LyricLine {
                    time_ms: start + n as u64 * 3_250,
                    text: word.into(),
                    end_ms: None,
                    translation: None,
                    words: vec![],
                    vocal_curve_ms: vec![],
                });
            }
        }
        LyricsBundle {
            synced: true,
            instrumental: false,
            source: "fixture".into(),
            track_id: "track".into(),
            lines,
            plain: None,
        }
    }

    fn audio(starts: &[u64]) -> TrackWaveformMap {
        let mut map = TrackWaveformMap {
            duration_ms: 230_000,
            covered_ms: 230_000,
            is_complete: true,
            sections: vec![WaveformSection {
                start_ms: 0,
                end_ms: 230_000,
                kind: WaveformSectionKind::Verse,
                intensity: 140,
            }],
            ..Default::default()
        };
        let spans: Vec<_> = starts.iter().map(|&at| at..at + 17_000).collect();
        refrain::mark(&mut map, &spans);
        map
    }

    fn aligned(bundle: &LyricsBundle, starts: &[u64], offset: i64) -> Vec<u64> {
        let mut map = audio(starts);
        LyricHooks::from_lyrics(bundle, offset).apply(&mut map);
        assert!(map.sections.len() <= rytm_core::MAX_WAVEFORM_SECTIONS);
        assert!(
            map.sections
                .windows(2)
                .all(|w| w[0].end_ms == w[1].start_ms)
        );
        assert_eq!(map.sections.last().unwrap().end_ms, map.duration_ms);
        map.sections
            .iter()
            .filter(|s| s.kind == WaveformSectionKind::Chorus)
            .map(|s| s.start_ms)
            .collect()
    }

    const PHRASE: &[&str] = &[
        "The spark",
        "Run again",
        "雲を追い越して",
        "夕日を探す",
        "The open road",
        "街に帰ろう",
    ];

    #[test]
    fn snaps_to_vocals_and_keeps_an_instrumental_reprise() {
        let mut b = fixture(&[42_200, 119_700], PHRASE);
        b.lines[0].text = "THE… SPARK!".into();
        b.lines[1].time_ms += 590;
        assert_eq!(
            aligned(&b, &[40_500, 120_000, 181_000], 350),
            [41_850, 119_350, 181_000]
        );
        assert_eq!(aligned(&b, &[40_500, 120_000], -500), [42_700, 120_200]);
    }

    #[test]
    fn an_identical_lead_in_does_not_pull_a_refrain_back_one_line() {
        let mut lyrics = vec!["Hold on"];
        lyrics.extend(PHRASE);
        let mut b = fixture(&[42_200, 119_700], &lyrics);
        b.lines[lyrics.len() + 1].time_ms += 380;
        assert_eq!(
            aligned(&b, &[45_450, 122_950, 182_000], 0),
            [45_450, 123_330, 182_000]
        );
        assert_eq!(aligned(&b, &[45_450, 122_950], 450), [45_000, 122_880]);
    }

    #[test]
    fn three_matching_prechorus_lines_are_not_the_chorus() {
        let mut lyrics = vec!["扉を開けて", "手を伸ばした", "もう少しだけ"];
        lyrics.extend(PHRASE);
        let b = fixture(&[30_000, 100_000, 170_000], &lyrics);
        let expected = [39_750, 109_750, 179_750];
        assert_eq!(aligned(&b, &expected, 0), expected);
        assert_eq!(aligned(&b, &[39_100, 110_340, 179_850], 0), expected);
    }

    #[test]
    fn one_accidental_alignment_is_not_evidence_for_skipping_a_line() {
        let b = fixture(&[42_200, 119_700], PHRASE);
        assert_eq!(aligned(&b, &[45_450, 119_700], 0), [42_200, 119_700]);
    }

    #[test]
    fn intro_that_quotes_the_middle_never_beats_the_full_phrase() {
        let mut b = fixture(&[400], &PHRASE[3..]);
        b.lines
            .extend(fixture(&[61_000, 136_000, 193_000], PHRASE).lines);
        assert_eq!(
            aligned(&b, &[69_000, 144_000, 201_000], 0),
            [61_000, 136_000, 193_000]
        );
    }

    #[test]
    fn a_repeated_verse_and_hook_can_end_with_an_extra_hook() {
        let mut b = fixture(
            &[15_000, 85_000],
            &[
                "Starting now",
                "One more time",
                "Over again",
                "Into the sky",
            ],
        );
        b.lines
            .extend(fixture(&[28_000, 98_000, 141_000], PHRASE).lines);
        assert_eq!(
            aligned(&b, &[39_000, 160_000], 0),
            [28_000, 98_000, 141_000]
        );
    }

    #[test]
    fn two_similar_opening_lines_do_not_merge_different_sections() {
        let mut b = fixture(&[32_000, 95_000, 160_000], PHRASE);
        let bridge = [
            "The spark",
            "Run again",
            "Cross the river",
            "Beneath the moon",
        ];
        b.lines.extend(fixture(&[16_000, 75_000], &bridge).lines);
        assert_eq!(
            aligned(&b, &[31_000, 161_000], 0),
            [32_000, 95_000, 160_000]
        );
    }

    #[test]
    fn an_ad_lib_or_mismatched_lyrics_cannot_redirect_audio() {
        let raw = [42_000, 128_000];
        for b in [
            fixture(&[45_000, 130_000], &["ya", "Oh", "ya", "Oh", "ya"]),
            fixture(&[45_000, 130_000], &PHRASE[..2]),
            fixture(&[80_000, 170_000], PHRASE),
            fixture(&[45_000, 130_000, 250_000], PHRASE),
            LyricsBundle {
                synced: false,
                ..fixture(&[45_000, 130_000], PHRASE)
            },
        ] {
            assert_eq!(aligned(&b, &raw, 0), raw);
        }
    }

    #[test]
    fn live_map_with_only_a_short_measured_prefix_can_use_full_lyrics() {
        let hints = LyricHooks::from_lyrics(&fixture(&[47_000, 126_000], PHRASE), 0);
        let mut map = TrackWaveformMap {
            covered_ms: 3_000,
            duration_ms: 230_000,
            ..Default::default()
        };
        hints.apply(&mut map);
        assert_eq!(
            map.sections
                .iter()
                .filter(|s| s.kind == WaveformSectionKind::Chorus)
                .count(),
            2
        );
        assert_eq!(map.covered_ms, 3_000);
        assert!(!map.is_complete);
        assert!(map.peaks.is_empty());
    }
}
