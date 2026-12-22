pub use rytm_core::i18n::Locale;

pub const fn tr_pair(locale: Locale, en: &'static str, ja: &'static str) -> &'static str {
    match locale {
        Locale::En => en,
        Locale::Ja => ja,
    }
}

macro_rules! labels {
    ($($key:ident => $en:literal, $ja:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Text { $($key,)* }

        impl Text {
            pub const ALL: &[Self] = &[$(Self::$key,)*];

            pub const fn in_locale(self, locale: Locale) -> &'static str {
                match (self, locale) {
                    $((Self::$key, Locale::En) => $en, (Self::$key, Locale::Ja) => $ja,)*
                }
            }
        }
    };
}

labels! {
    App => "UltraFastYT", "UltraFastYT";
    Music => "Music", "音楽";
    YouTube => "YouTube", "YouTube";
    Home => "Home", "ホーム";
    Explore => "Explore & Charts", "探索・チャート";
    Discover => "Discover", "ディスカバリー";
    Library => "Library", "ライブラリ";
    Search => "Search", "検索";
    Artist => "Artist", "アーティスト";
    Album => "Album", "アルバム";
    SearchOrPaste => "Search or paste a media URL", "検索またはメディア URL を貼り付け";
    SearchYouTube => "Search YouTube", "YouTube を検索";
    NewPlaylistName => "New playlist name", "新しいプレイリストの名前";
    AskCopilot => "Ask about music or playback…", "音楽や再生について聞いてみる…";
    Liked => "Liked", "高評価";
    Playlists => "Playlists", "プレイリスト";
    History => "History", "再生履歴";
    Subscriptions => "Subscriptions", "登録チャンネル";
    WatchLater => "Watch later", "後で見る";
    Queue => "Queue", "再生キュー";
    Play => "Play", "再生";
    Pause => "Pause", "一時停止";
    Next => "Next", "次の曲";
    Previous => "Previous", "前の曲";
    SeekBackward => "Skip back 5 seconds", "5秒戻る";
    SeekForward => "Skip forward 5 seconds", "5秒進む";
    VolumeUp => "Volume up", "音量を上げる";
    VolumeDown => "Volume down", "音量を下げる";
    Mute => "Mute", "ミュート";
    Unmute => "Unmute", "ミュート解除";
    NothingPlaying => "Nothing playing", "再生中の項目はありません";
    MiniPlayer => "Mini player", "ミニプレイヤー";
    Stage => "Player", "プレイヤー";
    Lyrics => "Lyrics", "歌詞";
    Eq => "Equalizer", "イコライザー";
    Cinema => "Cinema", "シネマ";
    Fullscreen => "Fullscreen", "全画面表示";
    VideoPending => "Native video is in development", "ネイティブ動画機能は開発中です";
    Copilot => "AI Copilot", "AI Copilot";
    CodexCli => "Codex CLI", "Codex CLI";
    CommandPalette => "Command palette", "コマンドパレット";
    Settings => "Settings", "設定";
    Theme => "Theme", "テーマ";
    Language => "Language", "言語";
    SignIn => "Sign in", "ログイン";
    SwitchAccount => "Switch account", "アカウントを切り替える";
    CheckForUpdates => "Check for updates", "アップデートを確認";
    UpdateAvailable => "Update available", "アップデートが利用可能です";
    Shortcuts => "Keyboard shortcuts", "キーボードショートカット";
    Close => "Close", "閉じる";
    Loading => "Loading…", "読み込み中…";
    NetworkError => "Network error", "ネットワークエラー";
    AudioError => "Audio device error", "オーディオ機器のエラー";
    UnsupportedDrop => "Drop an audio file or wallpaper image.", "音声ファイルか壁紙画像をドロップしてください。";
    SponsorSkipped => "Segment skipped", "区間をスキップしました";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_use_copilot_branding() {
        let disallowed = ['コ', 'パ', 'イ', 'ロ', 'ッ', 'ト']
            .iter()
            .collect::<String>();
        for locale in Locale::all() {
            for label in Text::ALL {
                let value = label.in_locale(locale);
                assert!(
                    !value.is_empty() && !value.contains(&disallowed),
                    "{label:?}"
                );
            }
            assert_eq!(Text::Copilot.in_locale(locale), "AI Copilot");
            assert_eq!(Text::CodexCli.in_locale(locale), "Codex CLI");
        }
    }
}
