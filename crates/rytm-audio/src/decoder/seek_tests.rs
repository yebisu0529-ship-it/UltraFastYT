use super::*;
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
const WINDOW_FRAMES: usize = RATE as usize / 10;

fn marked_wav() -> Vec<u8> {
    let frames = RATE * 5;
    let data_len = frames * 4;
    let mut wav = Vec::with_capacity(data_len as usize + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for frame in 0..frames {
        let t = f64::from(frame) / f64::from(RATE);
        let sweep = (TAU * t * (140.0 + 23.0 * t)).sin();
        let upper = (TAU * t * (320.0 + 71.0 * t)).sin();
        let accent = if frame % RATE < RATE / 5 { 1.0 } else { 0.55 };
        let left = ((sweep + upper) * accent * 9_000.0) as i16;
        let right = ((sweep - upper) * accent * 7_000.0) as i16;
        wav.extend_from_slice(&left.to_le_bytes());
        wav.extend_from_slice(&right.to_le_bytes());
    }
    wav
}

fn read_frames(source: &mut DecodedSource, frames: usize) -> Vec<f32> {
    let mut pcm = vec![0.0; frames * 2];
    assert_eq!(
        source.read(&mut pcm),
        pcm.len(),
        "{:?}",
        source.take_error()
    );
    pcm
}

fn frame_at(ms: usize) -> usize {
    ms * RATE as usize / 1_000
}

#[test]
fn wav_seek_starts_at_the_requested_frame() {
    let mut source = DecodedSource::open_bytes(marked_wav(), RATE).unwrap();
    let reference = read_frames(&mut source, frame_at(5_000));
    assert!(source.seek_ms(5_001).is_err());
    for ms in [2_031, 47, 3_667, 0] {
        source.seek_ms(ms as u64).unwrap();
        let actual = read_frames(&mut source, WINDOW_FRAMES);
        let start = frame_at(ms) * 2;
        assert!(
            actual == reference[start..start + actual.len()],
            "WAV seek to {ms} ms landed at frame {}, expected {}",
            reference
                .windows(actual.len())
                .step_by(2)
                .position(|window| window == actual)
                .unwrap_or(usize::MAX),
            frame_at(ms),
        );
    }
    source.seek_ms(4_999).unwrap();
    let tail = read_frames(&mut source, frame_at(1));
    assert_eq!(tail, reference[2 * frame_at(4_999)..]);
    assert_eq!(source.read(&mut [0.0; 2]), 0);
    assert!(source.take_error().is_none());
}

fn encode_opus(container: &str) -> Option<Vec<u8>> {
    let Some(ffmpeg) = ffmpeg_candidates().into_iter().next() else {
        eprintln!("Skipping {container}/Opus seek test because FFmpeg is unavailable");
        return None;
    };
    let mut probe = Command::new(&ffmpeg);
    hide_ffmpeg_window(&mut probe);
    let encoders = probe.args(["-hide_banner", "-encoders"]).output().unwrap();
    assert!(encoders.status.success(), "FFmpeg encoder listing failed");
    let encoders = String::from_utf8_lossy(&encoders.stdout);
    let encoder = ["libopus", "opus"].into_iter().find(|name| {
        encoders
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(*name))
    });
    let Some(encoder) = encoder else {
        eprintln!("Skipping {container}/Opus seek test because FFmpeg has no Opus encoder");
        return None;
    };
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/seek-qa-20261215");
    std::fs::create_dir_all(&scratch).unwrap();
    let output = scratch.join(format!("seek-{}.{container}", std::process::id()));
    let mut command = Command::new(ffmpeg);
    hide_ffmpeg_window(&mut command);
    command.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "wav",
        "-i",
        "pipe:0",
        "-c:a",
        encoder,
        "-strict",
        "experimental",
        "-b:a",
        "128k",
    ]);
    if container == "webm" {
        command.args(["-cluster_time_limit", "500"]);
    }
    let mut child = command
        .arg(&output)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = child.stdin.take().unwrap().write_all(&marked_wav());
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "FFmpeg: {}",
        String::from_utf8_lossy(&result.stderr),
    );
    input.unwrap();
    let bytes = std::fs::read(&output).unwrap();
    std::fs::remove_file(output).unwrap();
    Some(bytes)
}

fn correlation(actual: &[f32], reference: &[f32]) -> f64 {
    let (mut dot, mut left_energy, mut right_energy) = (0.0, 0.0, 0.0);
    for (&left, &right) in actual.iter().zip(reference).step_by(14) {
        let (left, right) = (f64::from(left), f64::from(right));
        dot += left * right;
        left_energy += left * left;
        right_energy += right * right;
    }
    dot / (left_energy * right_energy).sqrt()
}

#[test]
fn webm_opus_seek_matches_continuous_playback() {
    opus_seek_matches_continuous_playback("webm");
}

#[test]
fn ogg_opus_seek_matches_continuous_playback() {
    opus_seek_matches_continuous_playback("ogg");
}

fn opus_seek_matches_continuous_playback(container: &str) {
    let Some(bytes) = encode_opus(container) else {
        return;
    };
    let mut source = DecodedSource::open_bytes(bytes, RATE).unwrap();
    let reference = read_frames(&mut source, frame_at(4_000));
    for ms in [2_031, 47, 3_667, 1, 0] {
        source.seek_ms(ms as u64).unwrap();
        let pcm = read_frames(&mut source, WINDOW_FRAMES);
        let start = frame_at(ms);
        let search_radius = frame_at(40);
        let (best_frame, similarity) = (start.saturating_sub(search_radius)
            ..=start + search_radius)
            .map(|frame| (frame, correlation(&pcm, &reference[2 * frame..])))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let lag = best_frame as isize - start as isize;
        assert!(
            lag.unsigned_abs() <= frame_at(1) && similarity > 0.90,
            "{container}/Opus seek to {ms} ms shifted {lag} frames (correlation {similarity:.4})",
        );
    }
}
