pub const PLAMO_CREDIT_LINE: &str = "translated by PLaMo";
pub const PLAMO_CREDIT_FOOTER: &str = "translated by PLaMo\nBuilt with PLaMo";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionParagraph {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

fn decode_basic_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

fn strip_inline_markup(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Normalize subtitle text before translation (strips VTT markup, decodes entities, collapses spaces).
pub fn normalize_caption_text(raw: &str) -> String {
    let stripped = decode_basic_entities(&strip_inline_markup(raw));
    stripped
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

/// Split translated text into LINE-style chat bubbles (~`max_chars` max) while keeping brackets balanced.
pub fn split_chat_bubbles(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(16);
    let mut bubbles = Vec::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().count() <= max_chars {
            bubbles.push(trimmed.to_string());
            continue;
        }

        let mut current = String::new();
        let mut depth: usize = 0;
        let mut count: usize = 0;
        for ch in trimmed.chars() {
            current.push(ch);
            count += 1;
            if matches!(ch, '「' | '『' | '（' | '(' | '【') {
                depth += 1;
            } else if matches!(ch, '」' | '』' | '）' | ')' | '】') {
                depth = depth.saturating_sub(1);
            }

            let sentence_end = matches!(ch, '。' | '！' | '？' | '!' | '?');
            let soft_break = matches!(ch, '、' | ',' | ' ') && count >= (max_chars * 3) / 4;
            let hard_break = count >= max_chars * 2;
            if depth == 0 && ((sentence_end && count >= max_chars / 2) || soft_break || hard_break) {
                let piece = current.trim();
                if !piece.is_empty() {
                    bubbles.push(piece.to_string());
                }
                current.clear();
                count = 0;
            }
        }
        let rest = current.trim();
        if !rest.is_empty() {
            bubbles.push(rest.to_string());
        }
    }
    bubbles
}

fn parse_vtt_timestamp(raw: &str) -> Option<u64> {
    let token = raw.split_whitespace().next()?;
    let (hms, ms_part) = token.rsplit_once(['.', ','])?;
    let ms_digits: String = ms_part.chars().take(3).collect();
    let ms = format!("{ms_digits:0<3}").parse::<u64>().ok()?;
    let parts: Vec<u64> = hms
        .split(':')
        .map(|p| p.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    let secs = match parts.as_slice() {
        [m, s] => m.checked_mul(60)?.checked_add(*s)?,
        [h, m, s] => h
            .checked_mul(3600)?
            .checked_add(m.checked_mul(60)?)?
            .checked_add(*s)?,
        _ => return None,
    };
    Some(secs.saturating_mul(1000).saturating_add(ms))
}

fn extract_vtt_cues(vtt: &str) -> Vec<(u64, u64, String)> {
    let mut cues = Vec::new();
    let lines: Vec<&str> = vtt.lines().collect();
    let mut idx = 0;
    while idx < lines.len() {
        let line = lines[idx].trim();
        if let Some((left, right)) = line.split_once("-->")
            && let (Some(start_ms), Some(end_ms)) =
                (parse_vtt_timestamp(left), parse_vtt_timestamp(right))
        {
            idx += 1;
            let mut raw_text = Vec::new();
            while idx < lines.len() && !lines[idx].trim().is_empty() {
                let cleaned = normalize_caption_text(lines[idx]);
                if !cleaned.is_empty() {
                    raw_text.push(cleaned);
                }
                idx += 1;
            }
            if !raw_text.is_empty() {
                cues.push((start_ms, end_ms.max(start_ms), raw_text.join("\n")));
            }
            continue;
        }
        idx += 1;
    }
    cues
}

fn dedup_rolling_cue(prev_lines: &[String], cue_text: &str) -> (String, Vec<String>) {
    let cue_lines: Vec<String> = cue_text
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if cue_lines.is_empty() {
        return (String::new(), prev_lines.to_vec());
    }
    let mut keep_from = 0;
    let max_overlap = prev_lines.len().min(cue_lines.len());
    for k in (1..=max_overlap).rev() {
        if prev_lines[prev_lines.len() - k..] == cue_lines[..k] {
            keep_from = k;
            break;
        }
    }
    let novel = cue_lines[keep_from..].join(" ");
    (novel, cue_lines)
}

/// Group WebVTT cues into deduplicated 1–3 sentence paragraphs for LINE-style Talk translation.
pub fn group_vtt_into_paragraphs(vtt: &str) -> Vec<CaptionParagraph> {
    let cues = extract_vtt_cues(vtt);
    let mut paragraphs = Vec::new();
    let mut prev_cue_lines: Vec<String> = Vec::new();

    let mut cur_start = 0_u64;
    let mut cur_end = 0_u64;
    let mut cur_text = String::new();

    for (start_ms, end_ms, raw_text) in cues {
        let (novel, next_lines) = dedup_rolling_cue(&prev_cue_lines, &raw_text);
        prev_cue_lines = next_lines;
        let piece = novel.trim();
        if piece.is_empty() {
            if !cur_text.is_empty() {
                cur_end = cur_end.max(end_ms);
            }
            continue;
        }
        if !cur_text.is_empty() && start_ms.saturating_sub(cur_end) >= 1800 {
            paragraphs.push(CaptionParagraph {
                index: paragraphs.len(),
                start_ms: cur_start,
                end_ms: cur_end,
                text: cur_text.clone(),
            });
            cur_text.clear();
        }
        if cur_text.is_empty() {
            cur_start = start_ms;
            cur_end = end_ms;
            cur_text.push_str(piece);
        } else {
            if !cur_text.ends_with(piece) {
                if !cur_text.ends_with(' ') {
                    cur_text.push(' ');
                }
                cur_text.push_str(piece);
            }
            cur_end = cur_end.max(end_ms);
        }

        let char_len = cur_text.chars().count();
        let sentence_done = cur_text.ends_with(['.', '!', '?', '。', '！', '？']) && char_len >= 40;
        if sentence_done || char_len >= 180 {
            paragraphs.push(CaptionParagraph {
                index: paragraphs.len(),
                start_ms: cur_start,
                end_ms: cur_end,
                text: cur_text.clone(),
            });
            cur_text.clear();
        }
    }

    if !cur_text.is_empty() {
        paragraphs.push(CaptionParagraph {
            index: paragraphs.len(),
            start_ms: cur_start,
            end_ms: cur_end,
            text: cur_text,
        });
    }

    paragraphs
}

pub fn format_talk_export(items: &[(u64, String)]) -> String {
    let mut lines = Vec::with_capacity(items.len() + 2);
    for (ms, text) in items {
        let secs = ms / 1000;
        let mins = secs / 60;
        let rem = secs % 60;
        let body = text.trim();
        if !body.is_empty() {
            lines.push(format!("[{mins:02}:{rem:02}] {body}"));
        }
    }
    if lines.is_empty() {
        return PLAMO_CREDIT_FOOTER.to_string();
    }
    format!("{}\n\n{PLAMO_CREDIT_FOOTER}", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_chat_bubbles_respects_60_char_limit_and_brackets() {
        let short = "今日は良い天気ですね。";
        assert_eq!(split_chat_bubbles(short, 60), vec![short]);

        let bracketed = "彼が「とても大切な話があるんだ。明日もここに来てくれるかい？」と私に優しく微笑みかけました。そしてそのまま夕焼けの駅へと歩き出しました。";
        let parts = split_chat_bubbles(bracketed, 60);
        assert!(parts.len() >= 2, "expected multiple bubbles: {parts:?}");
        assert!(
            parts[0].contains("「") && parts[0].contains("」"),
            "should not split inside quotation brackets: {:?}",
            parts
        );
    }

    #[test]
    fn vtt_grouping_deduplicates_rolling_youtube_captions() {
        let vtt = "\
WEBVTT

00:00.000 --> 00:02.000
<c>Welcome back</c>
to the studio today.

00:02.000 --> 00:04.500
to the studio today.
<00:02.500><c>Let's test this synth sound cleanly.</c>

00:08.000 --> 00:10.000
Next segment after long pause.
";
        let paragraphs = group_vtt_into_paragraphs(vtt);
        assert_eq!(paragraphs.len(), 2, "paragraphs: {paragraphs:?}");
        assert_eq!(
            paragraphs[0].text,
            "Welcome back to the studio today. Let's test this synth sound cleanly."
        );
        assert_eq!(paragraphs[0].start_ms, 0);
        assert_eq!(paragraphs[1].text, "Next segment after long pause.");
        assert_eq!(paragraphs[1].start_ms, 8000);
    }

    #[test]
    fn talk_export_appends_plamo_credit_footer() {
        let out = format_talk_export(&[(65_000, "こんにちは".to_string())]);
        assert!(out.starts_with("[01:05] こんにちは"));
        assert!(out.ends_with("translated by PLaMo\nBuilt with PLaMo"));
    }
}
