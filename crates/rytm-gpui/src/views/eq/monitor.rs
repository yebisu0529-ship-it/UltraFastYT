use rytm_core::{EQ_FREQUENCIES_HZ, EqSettings, copilot::EqStatus};

use super::{clamp_gain, frequency_label};
use crate::{
    components::page::{PageFrame, space},
    i18n::Locale,
};

/// English and Japanese wording for one label, in that order.
pub(super) type Wording = (&'static str, &'static str);

fn say(locale: Locale, wording: Wording) -> &'static str {
    crate::i18n::tr_pair(locale, wording.0, wording.1)
}

/// The engine leaves its EQ stage out below this gain, so the screen calls such a curve flat.
const AUDIBLE_DB: f32 = 0.01;

/// What reaches the output, as far as the saved settings and the Copilot audition tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hearing {
    /// The engine plays a Copilot offer in place of the saved settings.
    Audition {
        track_only: bool,
    },
    PureDirect,
    Off,
    Flat,
    Shaped,
}

impl Hearing {
    pub(super) fn of(eq: &EqSettings, audition: Option<EqStatus>) -> Self {
        match audition {
            Some(EqStatus::Preview) => return Self::Audition { track_only: false },
            Some(EqStatus::Track) => return Self::Audition { track_only: true },
            _ => {}
        }
        if eq.pure_direct {
            Self::PureDirect
        } else if !eq.enabled {
            Self::Off
        } else if ToneChange::of(eq).is_none() {
            Self::Flat
        } else {
            Self::Shaped
        }
    }

    pub(super) fn curve_applied(self) -> bool {
        matches!(self, Self::Flat | Self::Shaped)
    }

    pub(super) fn headline(self) -> Wording {
        match self {
            Self::Shaped => ("Your EQ is shaping the sound", "EQ が音に反映されています"),
            Self::Flat => ("EQ on, flat curve", "EQ オン · フラット"),
            Self::Off => (
                "EQ is off. You hear the original sound.",
                "EQ はオフです。原音のまま出力します。",
            ),
            Self::PureDirect => (
                "Pure Direct is on. You hear the original sound.",
                "Pure Direct がオンです。原音のまま出力します。",
            ),
            Self::Audition { track_only: false } => {
                ("A Copilot audition is playing", "Copilot の試聴中です")
            }
            Self::Audition { track_only: true } => (
                "A Copilot sound is on for this track",
                "この曲だけ Copilot の音になっています",
            ),
        }
    }

    pub(super) fn detail(self, eq: &EqSettings, locale: Locale) -> String {
        let fixed = match self {
            Self::Shaped => {
                let tone = ToneChange::of(eq).describe(locale);
                return match locale {
                    Locale::En => format!("Change from the original: {tone}"),
                    Locale::Ja => format!("原音との差: {tone}"),
                };
            }
            Self::Flat if eq.loudness_norm => (
                "The tone matches the original. Only the volume is evened out.",
                "音色は原音と同じです。音量だけをそろえています。",
            ),
            Self::Flat => ("The tone matches the original.", "音色は原音と同じです。"),
            Self::Off | Self::PureDirect => (
                "Your curve and settings are kept. It stays this way until you choose With EQ.",
                "カーブと設定は残っています。「EQ あり」を選ぶまでこのままです。",
            ),
            Self::Audition { track_only: false } => (
                "It is temporary and differs from the saved curve below. Changing a setting here ends the audition.",
                "一時的な音で、下の保存済みカーブとは異なります。ここで設定を変えると試聴は終わります。",
            ),
            Self::Audition { track_only: true } => (
                "It differs from the saved curve below and ends with the track. Changing a setting here ends it now.",
                "下の保存済みカーブとは異なり、曲が変わると元に戻ります。ここで設定を変えるとすぐ元に戻ります。",
            ),
        };
        say(locale, fixed).to_owned()
    }

    pub(super) fn curve_caption(self) -> Wording {
        match self {
            Self::Flat | Self::Shaped => (
                "The 0 dB line is the original sound. The shaded area is what your EQ changes.",
                "0 dB の線が原音です。塗りの部分が EQ による変化です。",
            ),
            Self::Off | Self::PureDirect => (
                "This curve is saved but not applied right now.",
                "このカーブは保存されていますが、いまは適用されていません。",
            ),
            Self::Audition { .. } => (
                "This is your saved curve, not the Copilot sound playing now.",
                "これは保存済みのカーブで、いま鳴っている Copilot の音とは別です。",
            ),
        }
    }
}

/// The two sounds the compare control switches between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    WithEq,
    Original,
}

impl Side {
    pub(super) const BOTH: [Self; 2] = [Self::WithEq, Self::Original];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::WithEq => "eq-compare-with-eq",
            Self::Original => "eq-compare-original",
        }
    }

    pub(super) fn label(self) -> Wording {
        match self {
            Self::WithEq => ("With EQ", "EQ あり"),
            Self::Original => ("Original", "原音"),
        }
    }

    pub(super) fn hint(self) -> Wording {
        match self {
            Self::WithEq => (
                "Plays through your curve and processing. Pure Direct is turned off if it is on.",
                "カーブと各処理を通して出力します。Pure Direct がオンのときはオフにします。",
            ),
            Self::Original => (
                "Skips the EQ, volume leveling and limiter. This choice is saved like every setting here.",
                "EQ・音量調整・リミッターを通さずに出力します。この切り替えも設定として保存されます。",
            ),
        }
    }

    /// The side being heard. An audition is neither.
    pub(super) fn heard(hearing: Hearing) -> Option<Self> {
        match hearing {
            Hearing::Audition { .. } => None,
            Hearing::Off | Hearing::PureDirect => Some(Self::Original),
            Hearing::Flat | Hearing::Shaped => Some(Self::WithEq),
        }
    }

    /// Settings that make this side audible, or `None` when it already is.
    pub(super) fn choose(self, eq: &EqSettings, hearing: Hearing) -> Option<EqSettings> {
        if Self::heard(hearing) == Some(self) {
            return None;
        }
        Some(match self {
            Self::WithEq => EqSettings {
                enabled: true,
                pure_direct: false,
                ..eq.clone()
            },
            Self::Original => EqSettings {
                enabled: false,
                ..eq.clone()
            },
        })
    }
}

/// How the saved curve departs from the original sound, read off the settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ToneChange {
    boost: Option<(usize, f32)>,
    cut: Option<(usize, f32)>,
    sub_bass: f32,
}

impl ToneChange {
    pub(super) fn of(eq: &EqSettings) -> Self {
        let mut boost: Option<(usize, f32)> = None;
        let mut cut: Option<(usize, f32)> = None;
        for (band, gain) in eq.bands_db.map(clamp_gain).into_iter().enumerate() {
            if gain > AUDIBLE_DB && boost.is_none_or(|(_, top)| gain > top) {
                boost = Some((band, gain));
            }
            if gain < -AUDIBLE_DB && cut.is_none_or(|(_, low)| gain < low) {
                cut = Some((band, gain));
            }
        }
        let sub_bass = if eq.bass_boost.is_finite() && eq.bass_boost.abs() > AUDIBLE_DB {
            eq.bass_boost
        } else {
            0.0
        };
        Self {
            boost,
            cut,
            sub_bass,
        }
    }

    pub(super) fn is_none(self) -> bool {
        self.boost.is_none() && self.cut.is_none() && self.sub_bass == 0.0
    }

    /// Something is turned up, which is what clip protection exists for.
    pub(super) fn raises_level(self) -> bool {
        self.boost.is_some() || self.sub_bass > 0.0
    }

    pub(super) fn describe(self, locale: Locale) -> String {
        let band = |(band, gain): (usize, f32), en: &str, ja: &str| {
            let hz = frequency_label(EQ_FREQUENCIES_HZ[band]);
            match locale {
                Locale::En => format!("{en} up to {gain:+.1} dB at {hz}"),
                Locale::Ja => format!("{ja}最大 {gain:+.1} dB（{hz}）"),
            }
        };
        let mut parts = Vec::new();
        parts.extend(self.boost.map(|at| band(at, "boost", "ブースト")));
        parts.extend(self.cut.map(|at| band(at, "cut", "カット")));
        if self.sub_bass != 0.0 {
            parts.push(format!(
                "{} {:+.1} dB",
                say(locale, ("sub-bass", "サブベース")),
                self.sub_bass
            ));
        }
        if parts.is_empty() {
            say(locale, ("none", "なし")).to_owned()
        } else {
            parts.join(" · ")
        }
    }
}

/// Whether a note asks the listener to act or only explains what they hear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Weight {
    Calm,
    Caution,
}

/// Which of the two clip-protection switches are saved as on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClipGuard {
    Full,
    LimiterOnly,
    HeadroomOnly,
    Off,
}

impl ClipGuard {
    pub(super) fn of(eq: &EqSettings) -> Self {
        match (eq.auto_headroom, eq.true_peak_limiter) {
            (true, true) => Self::Full,
            (false, true) => Self::LimiterOnly,
            (true, false) => Self::HeadroomOnly,
            (false, false) => Self::Off,
        }
    }

    fn summary(self) -> Wording {
        match self {
            Self::Full => (
                "Boosts are turned down first, then the limiter holds the peaks.",
                "ブースト分を先に下げ、リミッターでピークを抑えます。",
            ),
            Self::LimiterOnly => (
                "The limiter holds the peaks. Boosts are not turned down first.",
                "リミッターでピークを抑えます。ブースト分は下げていません。",
            ),
            Self::HeadroomOnly => (
                "Boosts are turned down first. Peaks over the ceiling are only softened.",
                "ブースト分を先に下げます。上限を超えるピークは丸めるだけです。",
            ),
            Self::Off => (
                "Off. Loud peaks are only softened, so boosts can distort.",
                "オフです。大きなピークは丸めるだけなので、ブーストするとひずむことがあります。",
            ),
        }
    }

    /// The sentence the clip-protection card opens with for the sound being heard.
    pub(super) fn status(self, hearing: Hearing) -> Wording {
        match hearing {
            Hearing::Audition { .. } => (
                "The audition plays with Copilot's own settings.",
                "試聴中の音には Copilot 側の設定が使われます。",
            ),
            Hearing::Off | Hearing::PureDirect => (
                "Not in use while the original sound plays.",
                "原音のまま出力している間は働きません。",
            ),
            Hearing::Flat | Hearing::Shaped => self.summary(),
        }
    }

    /// What a listener should know about level when the curve turns something up.
    pub(super) fn level_note(self, tone: ToneChange) -> Option<(Weight, Wording)> {
        if !tone.raises_level() {
            return None;
        }
        Some(match self {
            Self::Full => (
                Weight::Calm,
                (
                    "The overall level is lowered to match your boosts, so it can sound quieter than the original.",
                    "ブーストに合わせて全体の音量を下げています。原音より小さく聞こえることがあります。",
                ),
            ),
            Self::LimiterOnly => (
                Weight::Caution,
                (
                    "Your boosts lean on the limiter alone. Auto headroom keeps them cleaner.",
                    "ブーストをリミッターだけで抑えています。自動ヘッドルームをオンにすると音がつぶれにくくなります。",
                ),
            ),
            Self::HeadroomOnly => (
                Weight::Caution,
                (
                    "The limiter is off, so loud peaks can distort.",
                    "リミッターがオフのため、大きなピークでひずむことがあります。",
                ),
            ),
            Self::Off => (
                Weight::Caution,
                (
                    "Clip protection is off, so your boosts can distort.",
                    "音割れ対策がオフのため、ブーストした音がひずむことがあります。",
                ),
            ),
        })
    }
}

/// Where the measured true peak sits against the marks on its meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Peak {
    Unknown,
    Clear,
    High,
    Over,
}

impl Peak {
    pub(super) const HIGH_DBTP: f32 = -1.0;
    pub(super) const OVER_DBTP: f32 = 0.0;

    pub(super) fn of(true_peak_dbtp: Option<f32>) -> Self {
        match true_peak_dbtp.filter(|peak| peak.is_finite()) {
            None => Self::Unknown,
            Some(peak) if peak >= Self::OVER_DBTP => Self::Over,
            Some(peak) if peak >= Self::HIGH_DBTP => Self::High,
            Some(_) => Self::Clear,
        }
    }

    pub(super) fn label(self) -> Option<Wording> {
        match self {
            Self::Unknown => None,
            Self::Clear => Some(("Headroom left", "余裕あり")),
            Self::High => Some(("Above −1 dBTP", "−1 dBTP 以上")),
            Self::Over => Some(("Over 0 dBTP", "0 dBTP 超")),
        }
    }
}

/// The part of the settings a preset replaces and a recall brings back.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Curve {
    preset: String,
    bands_db: [f32; 10],
}

impl Curve {
    pub(super) fn of(eq: &EqSettings) -> Self {
        Self {
            preset: eq.preset.clone(),
            bands_db: eq.bands_db.map(clamp_gain),
        }
    }

    pub(super) fn apply(self, eq: &mut EqSettings) {
        eq.preset = self.preset;
        eq.bands_db = self.bands_db;
    }

    fn sounds_like(&self, other: &Self) -> bool {
        self.bands_db
            .iter()
            .zip(other.bands_db)
            .all(|(a, b)| (a - b).abs() < AUDIBLE_DB)
    }
}

/// Which curve the recall button leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Recall {
    Before,
    After,
}

impl Recall {
    /// The curves live in this screen's state, so leaving the screen forgets them.
    pub(super) const HINT: Wording = (
        "Remembered only while this screen stays open.",
        "この画面を開いている間だけ覚えています。",
    );

    pub(super) fn label(self) -> Wording {
        match self {
            Self::Before => (
                "Back to the curve before your changes",
                "変更前のカーブに戻す",
            ),
            Self::After => ("Back to your changed curve", "変更後のカーブに戻す"),
        }
    }
}

/// Keeps the curve this visit started from, so trying presets or dragging bands never loses it,
/// and the curve a recall left behind, so the recall itself can be taken back.
#[derive(Debug, Default)]
pub(super) struct CurveMemory {
    before: Option<Curve>,
    after: Option<Curve>,
}

impl CurveMemory {
    /// Call with the curve an edit is about to replace.
    pub(super) fn edited(&mut self, outgoing: &Curve) {
        self.after = None;
        if self.before.is_none() {
            self.before = Some(outgoing.clone());
        }
    }

    pub(super) fn offer(&self, current: &Curve) -> Option<Recall> {
        let differs = |kept: &Option<Curve>| kept.as_ref().is_some_and(|c| !c.sounds_like(current));
        if differs(&self.before) {
            Some(Recall::Before)
        } else if differs(&self.after) {
            Some(Recall::After)
        } else {
            None
        }
    }

    /// Hands out the curve to switch to and remembers the one being left.
    pub(super) fn recall(&mut self, current: &Curve) -> Option<Curve> {
        match self.offer(current)? {
            Recall::Before => {
                self.after = Some(current.clone());
                self.before.clone()
            }
            Recall::After => self.after.take(),
        }
    }
}

/// Width-dependent choices in one place, so a narrow window stays consistent across sections.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    pub frame: PageFrame,
    pub curve: f32,
    pub side: Option<f32>,
    pub graph_height: f32,
    pub bands_per_row: usize,
    inner: f32,
}

impl Layout {
    pub(super) const CARD_PAD: f32 = space::M;

    pub(super) fn new(width: f32, height: f32, glass: bool) -> Self {
        let width = if width.is_finite() { width } else { 0.0 };
        let frame = PageFrame::new(width);
        let single_row = width >= 960.0 - crate::components::sidebar::SIDEBAR_WIDTH;
        // One of three columns, so the panes above and below stand on the same lines.
        let side = (width >= 1200.0).then(|| (frame.column - 2.0 * frame.gutter) / 3.0);
        let curve = side.map_or(frame.column, |w| frame.column - frame.gutter - w);
        let inner = curve
            - if glass {
                2.0 * (Self::CARD_PAD + 1.0)
            } else {
                0.0
            };
        Self {
            frame,
            curve,
            side,
            inner,
            graph_height: (height - if single_row { 610.0 } else { 660.0 }).clamp(164.0, 320.0),
            bands_per_row: if single_row { 10 } else { 5 },
        }
    }

    pub(super) fn compact(self) -> bool {
        self.inner < 550.0
    }

    pub(super) fn gutter(self) -> f32 {
        (self.inner / 20.0).max(space::XXL)
    }

    pub(super) fn shows_frequency(self, band: usize) -> bool {
        (self.inner >= 540.0 || band.is_multiple_of(2) || band == 9)
            && (self.inner >= 460.0 || band != 8)
    }

    pub(super) fn stack_energy(self) -> bool {
        self.side.unwrap_or(self.frame.column) < 640.0
    }

    pub(super) fn stack_panels(self) -> bool {
        self.frame.column < 760.0
    }
}

/// The three tonal regions the ten bands fall into, as `(first band, band count, name)`.
pub(super) const ZONES: [(usize, usize, Wording); 3] = [
    (0, 3, ("Bass", "低音")),
    (3, 4, ("Mids", "中音")),
    (7, 3, ("Treble", "高音")),
];

/// Where a zone starts and ends across the plot, as fractions of its width. Zones meet halfway
/// between neighbouring bands.
pub(super) fn zone_span(first: usize, count: usize) -> (f32, f32) {
    let last = (EQ_FREQUENCIES_HZ.len() - 1) as f32;
    let edge = |band: usize| (band as f32 - 0.5).clamp(0.0, last) / last;
    (edge(first), edge(first + count))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eq(bands_db: [f32; 10]) -> EqSettings {
        EqSettings {
            bands_db,
            preset: "Custom".into(),
            ..EqSettings::default()
        }
    }

    /// Width the page and card padding leave for the plot, which the axis thresholds assume.
    fn plot_width(layout: Layout) -> f32 {
        layout.inner - 2.0 * layout.gutter()
    }

    fn bass_boosted() -> [f32; 10] {
        [6.0, 5.0, 3.0, 1.5, 0.0, 0.0, 0.0, -2.5, 0.0, 0.0]
    }

    fn every_hearing() -> [Hearing; 6] {
        [
            Hearing::Shaped,
            Hearing::Flat,
            Hearing::Off,
            Hearing::PureDirect,
            Hearing::Audition { track_only: false },
            Hearing::Audition { track_only: true },
        ]
    }

    fn assert_bilingual(context: &str, (en, ja): Wording) {
        let katakana_brand = ['コ', 'パ', 'イ', 'ロ', 'ッ', 'ト']
            .iter()
            .collect::<String>();
        assert!(!en.trim().is_empty() && !ja.trim().is_empty(), "{context}");
        assert!(
            en.chars().all(|c| c.is_ascii() || c == '−'),
            "{context}: {en}"
        );
        assert!(!ja.is_ascii(), "{context}: {ja}");
        assert!(!ja.contains(&katakana_brand), "{context}: {ja}");
        assert!(!en.contains('—') && !ja.contains('—'), "{context}");
    }

    #[test]
    fn hearing_follows_the_bypass_switches_and_a_copilot_audition() {
        let shaped = eq(bass_boosted());
        assert_eq!(Hearing::of(&shaped, None), Hearing::Shaped);
        assert_eq!(Hearing::of(&eq([0.0; 10]), None), Hearing::Flat);
        assert_eq!(Hearing::of(&eq([0.004; 10]), None), Hearing::Flat);

        let mut shelf_only = eq([0.0; 10]);
        shelf_only.bass_boost = 3.0;
        assert_eq!(Hearing::of(&shelf_only, None), Hearing::Shaped);

        let mut off = shaped.clone();
        off.enabled = false;
        assert_eq!(Hearing::of(&off, None), Hearing::Off);

        let mut pure = shaped.clone();
        pure.pure_direct = true;
        assert_eq!(Hearing::of(&pure, None), Hearing::PureDirect);
        pure.enabled = false;
        assert_eq!(Hearing::of(&pure, None), Hearing::PureDirect);

        for saved in [&shaped, &off, &pure] {
            assert_eq!(
                Hearing::of(saved, Some(EqStatus::Preview)),
                Hearing::Audition { track_only: false }
            );
            assert_eq!(
                Hearing::of(saved, Some(EqStatus::Track)),
                Hearing::Audition { track_only: true }
            );
            for ended in [
                EqStatus::Restored,
                EqStatus::Saved,
                EqStatus::Undone,
                EqStatus::Expired,
            ] {
                assert_eq!(Hearing::of(saved, Some(ended)), Hearing::of(saved, None));
            }
        }

        for hearing in every_hearing() {
            assert_eq!(
                hearing.curve_applied(),
                matches!(hearing, Hearing::Flat | Hearing::Shaped)
            );
            assert_eq!(
                hearing.curve_applied(),
                Side::heard(hearing) == Some(Side::WithEq)
            );
        }
    }

    #[test]
    fn comparing_flips_only_the_bypass_switches_and_never_fakes_a_change() {
        let mut saved = eq(bass_boosted());
        saved.bass_boost = 2.0;
        saved.crossfade_secs = 4.0;
        saved.crossfeed = "jmeier".into();
        saved.loudness_norm = false;
        saved.auto_headroom = false;

        let heard = Hearing::of(&saved, None);
        assert_eq!(Side::heard(heard), Some(Side::WithEq));
        assert_eq!(Side::WithEq.choose(&saved, heard), None);

        let original = Side::Original.choose(&saved, heard).unwrap();
        assert_eq!(
            original,
            EqSettings {
                enabled: false,
                ..saved.clone()
            }
        );
        let heard = Hearing::of(&original, None);
        assert_eq!(Side::heard(heard), Some(Side::Original));
        assert_eq!(Side::Original.choose(&original, heard), None);
        assert_eq!(Side::WithEq.choose(&original, heard).unwrap(), saved);

        let mut pure = saved.clone();
        pure.pure_direct = true;
        let heard = Hearing::of(&pure, None);
        assert_eq!(Side::heard(heard), Some(Side::Original));
        assert_eq!(Side::Original.choose(&pure, heard), None);
        let back = Side::WithEq.choose(&pure, heard).unwrap();
        assert_eq!(Hearing::of(&back, None), Hearing::Shaped);
        assert_eq!(back, saved);

        // Neither side is the audition, so both stay available and lead somewhere real.
        let audition = Hearing::of(&saved, Some(EqStatus::Preview));
        assert_eq!(Side::heard(audition), None);
        assert_eq!(Side::WithEq.choose(&saved, audition).unwrap(), saved);
        assert_eq!(
            Hearing::of(&Side::Original.choose(&saved, audition).unwrap(), None),
            Hearing::Off
        );
    }

    #[test]
    fn tone_change_names_the_largest_boost_cut_and_the_shelf() {
        let mut shaped = eq(bass_boosted());
        shaped.bass_boost = 3.0;
        let tone = ToneChange::of(&shaped);
        assert!(!tone.is_none() && tone.raises_level());
        assert_eq!(
            tone.describe(Locale::En),
            "boost up to +6.0 dB at 32 Hz · cut up to -2.5 dB at 4 kHz · sub-bass +3.0 dB"
        );
        assert_eq!(
            tone.describe(Locale::Ja),
            "ブースト最大 +6.0 dB（32 Hz） · カット最大 -2.5 dB（4 kHz） · サブベース +3.0 dB"
        );

        let cut_only = ToneChange::of(&eq([0.0, 0.0, -4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -4.0]));
        assert!(!cut_only.is_none() && !cut_only.raises_level());
        assert_eq!(cut_only.describe(Locale::En), "cut up to -4.0 dB at 125 Hz");

        let flat = ToneChange::of(&eq([0.0; 10]));
        assert!(flat.is_none() && !flat.raises_level());
        assert_eq!(flat.describe(Locale::En), "none");
        assert_eq!(flat.describe(Locale::Ja), "なし");

        let mut broken = eq([
            f32::NAN,
            f32::INFINITY,
            -40.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ]);
        broken.bass_boost = f32::NAN;
        assert_eq!(
            ToneChange::of(&broken).describe(Locale::En),
            "cut up to -12.0 dB at 125 Hz"
        );
    }

    #[test]
    fn clip_guard_cautions_only_when_boosts_are_left_unprotected() {
        let boosted = ToneChange::of(&eq(bass_boosted()));
        let cut = ToneChange::of(&eq([-3.0; 10]));
        let flat = ToneChange::of(&eq([0.0; 10]));
        let guard = |auto_headroom, true_peak_limiter| {
            ClipGuard::of(&EqSettings {
                auto_headroom,
                true_peak_limiter,
                ..EqSettings::default()
            })
        };
        assert_eq!(guard(true, true), ClipGuard::Full);
        assert_eq!(guard(false, true), ClipGuard::LimiterOnly);
        assert_eq!(guard(true, false), ClipGuard::HeadroomOnly);
        assert_eq!(guard(false, false), ClipGuard::Off);

        for state in [
            ClipGuard::Full,
            ClipGuard::LimiterOnly,
            ClipGuard::HeadroomOnly,
            ClipGuard::Off,
        ] {
            assert_eq!(state.level_note(cut), None);
            assert_eq!(state.level_note(flat), None);
            let (weight, wording) = state.level_note(boosted).unwrap();
            assert_eq!(weight == Weight::Calm, state == ClipGuard::Full);
            assert_bilingual("level note", wording);
            assert_bilingual("guard summary", state.summary());
            for hearing in every_hearing() {
                let status = state.status(hearing);
                assert_bilingual("guard status", status);
                assert_eq!(status == state.summary(), hearing.curve_applied());
            }
        }
    }

    #[test]
    fn peak_state_matches_the_marks_on_the_meter() {
        assert_eq!(Peak::of(None), Peak::Unknown);
        assert_eq!(Peak::of(Some(f32::NAN)), Peak::Unknown);
        assert_eq!(Peak::of(Some(-6.0)), Peak::Clear);
        assert_eq!(Peak::of(Some(-1.01)), Peak::Clear);
        assert_eq!(Peak::of(Some(-1.0)), Peak::High);
        assert_eq!(Peak::of(Some(-0.01)), Peak::High);
        assert_eq!(Peak::of(Some(0.0)), Peak::Over);
        assert_eq!(Peak::of(Some(1.4)), Peak::Over);
        assert_eq!(Peak::Unknown.label(), None);
        for state in [Peak::Clear, Peak::High, Peak::Over] {
            assert_bilingual("peak", state.label().unwrap());
        }
    }

    #[test]
    fn curve_memory_keeps_the_starting_curve_through_presets_and_recalls() {
        let named = |preset: &str, bands_db: [f32; 10]| Curve {
            preset: preset.into(),
            bands_db,
        };
        let start = named("Custom", bass_boosted());
        let bass = named(
            "Bass Boost",
            [6.0, 5.0, 3.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        );
        let vocal = named(
            "Vocal",
            [-1.0, -0.5, 0.2, 1.4, 2.8, 3.4, 2.6, 1.2, 0.4, 0.0],
        );

        let mut memory = CurveMemory::default();
        assert_eq!(memory.offer(&start), None);
        assert_eq!(memory.recall(&start), None);

        memory.edited(&start);
        assert_eq!(memory.offer(&bass), Some(Recall::Before));
        memory.edited(&bass);
        assert_eq!(memory.offer(&vocal), Some(Recall::Before));

        assert_eq!(memory.recall(&vocal), Some(start.clone()));
        assert_eq!(memory.offer(&start), Some(Recall::After));
        assert_eq!(memory.recall(&start), Some(vocal.clone()));
        assert_eq!(memory.offer(&vocal), Some(Recall::Before));
        assert_eq!(memory.recall(&vocal), Some(start.clone()));

        // A new edit from the starting curve drops the way forward but keeps the way back.
        memory.edited(&start);
        let tweaked = named("Custom", [1.0; 10]);
        assert_eq!(memory.offer(&tweaked), Some(Recall::Before));
        assert_eq!(memory.recall(&tweaked), Some(start.clone()));
        assert_eq!(memory.recall(&start), Some(tweaked));

        // Returning by hand leaves nothing to recall, whatever the preset is called.
        let mut memory = CurveMemory::default();
        memory.edited(&start);
        assert_eq!(memory.offer(&named("Renamed", bass_boosted())), None);
        assert_eq!(memory.recall(&start), None);

        for recall in [Recall::Before, Recall::After] {
            assert_bilingual("recall", recall.label());
        }
        assert_bilingual("recall hint", Recall::HINT);
        assert_ne!(Recall::Before.label(), Recall::After.label());
    }

    #[test]
    fn curve_round_trips_only_the_preset_and_bands() {
        let mut saved = eq(bass_boosted());
        saved.bass_boost = 4.0;
        saved.enabled = false;
        let curve = Curve::of(&saved);
        let mut other = EqSettings {
            crossfeed: "cmoy".into(),
            ..EqSettings::default()
        };
        curve.apply(&mut other);
        assert_eq!(other.preset, "Custom");
        assert_eq!(other.bands_db, bass_boosted());
        assert_eq!(
            other,
            EqSettings {
                preset: "Custom".into(),
                bands_db: bass_boosted(),
                crossfeed: "cmoy".into(),
                ..EqSettings::default()
            }
        );
        assert_eq!(
            Curve::of(&eq([
                f32::NAN,
                40.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0
            ]))
            .bands_db[..2],
            [0.0, 12.0]
        );
    }

    #[test]
    fn panes_and_band_centres_follow_the_same_frame() {
        for width in 316..=4000 {
            for glass in [false, true] {
                let layout = Layout::new(width as f32, 820.0, glass);
                let room = layout.curve + layout.side.map_or(0.0, |w| w + layout.frame.gutter);
                assert_eq!(room, layout.frame.column);
                assert_eq!(layout.side.is_some(), width >= 1200);
                assert_eq!(layout.bands_per_row, if width >= 736 { 10 } else { 5 });
                if layout.bands_per_row == 10 {
                    for band in 0..10 {
                        let control = layout.inner * (band as f32 + 0.5) / 10.0;
                        let point = layout.gutter() + plot_width(layout) * band as f32 / 9.0;
                        assert!((point - control).abs() < 0.001);
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_windows_keep_axis_labels_apart_and_stack_their_sections() {
        let for_width = |w| Layout::new(w, 820.0, true);
        // Narrowest content: the 360 px minimum window less the 44 px sidebar rail.
        let narrowest = 316;
        for width in narrowest..=1600 {
            let layout = for_width(width as f32);
            let shown: Vec<usize> = (0..10)
                .filter(|band| layout.shows_frequency(*band))
                .collect();
            assert_eq!((shown[0], shown[shown.len() - 1]), (0, 9), "width {width}");
            let step = plot_width(layout) / 9.0;
            let tightest = shown
                .windows(2)
                .map(|pair| (pair[1] - pair[0]) as f32 * step)
                .fold(f32::INFINITY, f32::min);
            assert!(
                tightest >= 33.0,
                "width {width}: labels {tightest} px apart"
            );
            let zones = ZONES.map(|(first, count, _)| {
                let (start, end) = zone_span(first, count);
                (end - start) * plot_width(layout)
            });
            assert!(
                zones.iter().all(|span| *span >= 48.0),
                "width {width}: {zones:?}"
            );
        }

        let small = for_width(narrowest as f32);
        assert!(small.compact() && small.stack_energy());
        assert!(small.stack_panels());
        assert_eq!((small.gutter(), small.bands_per_row), (32.0, 5));

        let wide = for_width(1280.0);
        assert!(!wide.compact() && wide.stack_energy());
        assert!(!wide.stack_panels());
        assert_eq!((wide.gutter(), wide.bands_per_row), (wide.inner / 20.0, 10));
        assert!((0..10).all(|band| wide.shows_frequency(band)));

        assert_eq!(for_width(f32::NAN), for_width(0.0));
        assert_eq!(
            plot_width(for_width(4000.0)),
            plot_width(for_width(PageFrame::WIDEST + 64.0))
        );
    }

    #[test]
    fn zones_cover_every_band_once_in_order() {
        let mut next = 0;
        let mut reached = 0.0;
        for (first, count, name) in ZONES {
            assert_eq!(first, next);
            assert!(count > 0);
            assert_bilingual("zone", name);
            let (start, end) = zone_span(first, count);
            assert_eq!(start, reached);
            assert!(end > start);
            next = first + count;
            reached = end;
        }
        assert_eq!(next, EQ_FREQUENCIES_HZ.len());
        assert_eq!(reached, 1.0);
    }

    #[test]
    fn every_state_reads_naturally_in_both_languages() {
        let mut shaped = eq(bass_boosted());
        shaped.bass_boost = 2.0;
        for hearing in every_hearing() {
            assert_bilingual("headline", hearing.headline());
            assert_bilingual("caption", hearing.curve_caption());
            let en = hearing.detail(&shaped, Locale::En);
            let ja = hearing.detail(&shaped, Locale::Ja);
            assert!(!en.is_empty() && !ja.is_ascii(), "{hearing:?}");
            assert_ne!(en, ja);
        }
        assert!(
            Hearing::Shaped
                .detail(&shaped, Locale::Ja)
                .contains("ブースト最大 +6.0 dB（32 Hz）")
        );
        let mut level_only = eq([0.0; 10]);
        assert!(
            Hearing::Flat
                .detail(&level_only, Locale::En)
                .contains("volume")
        );
        level_only.loudness_norm = false;
        assert!(
            !Hearing::Flat
                .detail(&level_only, Locale::En)
                .contains("volume")
        );

        for side in Side::BOTH {
            assert_bilingual("side", side.label());
            assert_bilingual("side hint", side.hint());
        }
        // The way back named in the bypassed state has to be the button the listener sees.
        for bypassed in [Hearing::Off, Hearing::PureDirect] {
            let (en, ja) = Side::WithEq.label();
            assert!(bypassed.detail(&shaped, Locale::En).contains(en));
            assert!(bypassed.detail(&shaped, Locale::Ja).contains(ja));
        }
        assert_ne!(Side::WithEq.id(), Side::Original.id());
        // The original side is a saved setting, and its hint has to say so.
        assert!(Side::Original.hint().0.contains("saved"));
        assert!(Side::Original.hint().1.contains("保存"));
    }
}
