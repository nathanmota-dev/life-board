//! The completion sound. `web/src/lib/chime.ts` plays it inside the window, which may not exist
//! when a phase ends, so this process plays the same two notes itself: a WAV, written once, played
//! with `pw-play` or `paplay`. With neither installed, the notification carries the file in its
//! `sound-file` hint and the notification service plays it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

const SAMPLE_RATE: u32 = 44_100;
/// The notes of `chime.ts`, a quarter of a second apart at most.
const NOTES_HZ: [f64; 2] = [880.0, 1318.5];
const NOTE_DELAY_S: f64 = 0.18;
const NOTE_LENGTH_S: f64 = 1.25;
const PEAK_GAIN: f64 = 0.18;
const ATTACK_S: f64 = 0.02;
const DECAY_END_S: f64 = 1.2;
const FLOOR_GAIN: f64 = 0.0001;
/// Players in the order of preference: PipeWire's, then PulseAudio's.
const PLAYERS: [&str; 2] = ["pw-play", "paplay"];

/// The gain of a note `at` seconds after it started: a linear attack, then an exponential decay.
fn gain(at: f64) -> f64 {
    if at < 0.0 || at > NOTE_LENGTH_S {
        0.0
    } else if at < ATTACK_S {
        PEAK_GAIN * at / ATTACK_S
    } else if at < DECAY_END_S {
        PEAK_GAIN * (FLOOR_GAIN / PEAK_GAIN).powf((at - ATTACK_S) / (DECAY_END_S - ATTACK_S))
    } else {
        FLOOR_GAIN
    }
}

/// The chime as a mono, 16-bit PCM WAV file.
pub fn wav() -> Vec<u8> {
    let length = NOTE_DELAY_S * (NOTES_HZ.len() - 1) as f64 + NOTE_LENGTH_S;
    let samples = (length * f64::from(SAMPLE_RATE)).ceil() as usize;
    let mut data = Vec::with_capacity(samples * 2);
    for index in 0..samples {
        let time = index as f64 / f64::from(SAMPLE_RATE);
        let value: f64 = NOTES_HZ
            .iter()
            .enumerate()
            .map(|(note, hz)| {
                let at = time - note as f64 * NOTE_DELAY_S;
                gain(at) * (std::f64::consts::TAU * hz * at).sin()
            })
            .sum();
        let sample = (value.clamp(-1.0, 1.0) * f64::from(i16::MAX)).round() as i16;
        data.extend(sample.to_le_bytes());
    }
    let size = data.len() as u32;
    let mut file = Vec::with_capacity(44 + data.len());
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend(1u16.to_le_bytes()); // PCM
    file.extend(1u16.to_le_bytes()); // Mono
    file.extend(SAMPLE_RATE.to_le_bytes());
    file.extend((SAMPLE_RATE * 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(data);
    file
}

/// Writes the WAV into `directory` unless a complete copy is already there; returns its path.
pub fn write(directory: &Path) -> std::io::Result<PathBuf> {
    let path = directory.join("life-board-chime.wav");
    let file = wav();
    if std::fs::metadata(&path).is_ok_and(|existing| existing.len() == file.len() as u64) {
        return Ok(path);
    }
    let temporary = directory.join(format!("life-board-chime.wav.{}", std::process::id()));
    std::fs::write(&temporary, file)?;
    std::fs::rename(temporary, &path)?;
    Ok(path)
}

/// The first player that exists in one of the `path` folders.
pub fn choose_player(path: &OsString, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let folders: Vec<PathBuf> = std::env::split_paths(path).collect();
    PLAYERS
        .iter()
        .find_map(|player| folders.iter().map(|folder| folder.join(player)).find(|candidate| exists(candidate)))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// The sound of the end of a phase.
#[derive(Debug, Clone)]
pub struct Chime {
    file: Option<PathBuf>,
    player: Option<PathBuf>,
}

impl Chime {
    /// Writes the WAV into `directory` and looks for a player in `PATH`. A failure only means no sound.
    pub fn prepare(directory: &Path) -> Self {
        let file = write(directory).inspect_err(|error| tracing::warn!("writing the chime failed: {error}")).ok();
        let player = std::env::var_os("PATH").and_then(|path| choose_player(&path, is_executable));
        Self { file, player }
    }

    /// Plays the chime and returns `None`; or, with no player, returns the file for the
    /// notification's `sound-file` hint.
    pub fn play(&self) -> Option<&Path> {
        let file = self.file.as_deref()?;
        let Some(player) = &self.player else { return Some(file) };
        let started = Command::new(player)
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(false)
            .spawn();
        match started {
            Ok(mut child) => {
                tokio::spawn(async move { child.wait().await });
                None
            }
            Err(error) => {
                tracing::warn!("playing the chime failed: {error}");
                Some(file)
            }
        }
    }

    #[cfg(test)]
    pub fn with(file: Option<PathBuf>, player: Option<PathBuf>) -> Self {
        Self { file, player }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn samples(file: &[u8]) -> Vec<f64> {
        file[44..]
            .chunks(2)
            .map(|pair| f64::from(i16::from_le_bytes([pair[0], pair[1]])) / f64::from(i16::MAX))
            .collect()
    }

    /// The strength of `hz` in `samples[from..to]`, by correlation with a sine and a cosine.
    fn strength(samples: &[f64], from: f64, to: f64, hz: f64) -> f64 {
        let (from, to) = ((from * f64::from(SAMPLE_RATE)) as usize, (to * f64::from(SAMPLE_RATE)) as usize);
        let (mut sine, mut cosine) = (0.0, 0.0);
        for (index, value) in samples.iter().enumerate().take(to).skip(from) {
            let angle = std::f64::consts::TAU * hz * index as f64 / f64::from(SAMPLE_RATE);
            sine += value * angle.sin();
            cosine += value * angle.cos();
        }
        sine.hypot(cosine) / (to - from) as f64
    }

    #[test]
    fn writes_a_valid_wav_of_the_expected_length() {
        let file = wav();
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(&file[8..16], b"WAVEfmt ");
        let u32_at = |at: usize| u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]);
        assert_eq!((u32_at(24), u32_at(28)), (SAMPLE_RATE, SAMPLE_RATE * 2));
        assert_eq!(&file[36..40], b"data");
        assert_eq!(u32_at(40) as usize, file.len() - 44);
        assert_eq!(u32_at(4) as usize, file.len() - 8);
        // 0.18 s + 1.25 s of 16-bit mono.
        assert_eq!(samples(&file).len(), (1.43 * f64::from(SAMPLE_RATE)).ceil() as usize);
        assert!(samples(&file).iter().all(|sample| sample.abs() <= 0.4), "soft, like the window's chime");
    }

    #[test]
    fn has_the_two_notes_of_the_window() {
        let samples = samples(&wav());
        // Only the first note sounds before 0.18 s; both do afterwards.
        let (first_alone, second_alone) =
            (strength(&samples, 0.03, 0.17, 880.0), strength(&samples, 0.03, 0.17, 1318.5));
        assert!(first_alone > 0.02 && second_alone < 0.002, "{first_alone} {second_alone}");
        let (first, second) = (strength(&samples, 0.2, 0.3, 880.0), strength(&samples, 0.2, 0.3, 1318.5));
        assert!(first > 0.015 && second > 0.015, "{first} {second}");
        assert!(strength(&samples, 0.2, 0.3, 1000.0) < 0.005, "nothing in between");
        // It fades out and ends in silence.
        assert!(strength(&samples, 1.2, 1.4, 880.0) < strength(&samples, 0.03, 0.17, 880.0) / 20.0);
        assert!(samples.last().expect("samples").abs() < 0.001);
    }

    #[test]
    fn shapes_each_note_like_the_window() {
        assert_eq!((gain(-0.1), gain(0.0)), (0.0, 0.0));
        assert!((gain(ATTACK_S) - PEAK_GAIN).abs() < 1e-9);
        assert!((gain(0.01) - PEAK_GAIN / 2.0).abs() < 1e-9);
        assert!(gain(0.5) < PEAK_GAIN && gain(0.5) > gain(1.0));
        assert_eq!(gain(1.22), FLOOR_GAIN);
        assert_eq!(gain(2.0), 0.0);
    }

    #[test]
    fn writes_the_file_once() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path()).expect("write");
        assert_eq!(std::fs::read(&path).expect("file"), wav());
        std::fs::write(&path, "x").expect("cut short");
        assert_eq!(write(dir.path()).expect("write again"), path);
        assert_eq!(std::fs::read(&path).expect("file"), wav());
        assert!(write(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn picks_the_player_that_is_installed() {
        let path = OsString::from("/usr/local/bin:/usr/bin");
        let exists = |installed: &'static [&'static str]| {
            move |candidate: &Path| installed.contains(&candidate.to_str().unwrap_or(""))
        };
        assert_eq!(
            choose_player(&path, exists(&["/usr/bin/paplay", "/usr/bin/pw-play"])),
            Some(PathBuf::from("/usr/bin/pw-play"))
        );
        assert_eq!(
            choose_player(&path, exists(&["/usr/local/bin/paplay"])),
            Some(PathBuf::from("/usr/local/bin/paplay"))
        );
        assert_eq!(choose_player(&path, exists(&["/opt/pw-play"])), None);
        assert_eq!(choose_player(&OsString::new(), exists(&[])), None);
    }

    #[tokio::test]
    async fn plays_with_the_player_or_hands_the_file_to_the_notification() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("chime.wav");
        let player = dir.path().join("player.sh");
        let log = dir.path().join("log");
        std::fs::write(&player, format!("#!/bin/sh\necho \"$1\" >{}\n", log.display())).expect("player");
        std::fs::set_permissions(&player, std::os::unix::fs::PermissionsExt::from_mode(0o755)).expect("executable");

        assert_eq!(Chime::with(Some(file.clone()), Some(player.clone())).play(), None);
        for _ in 0..200 {
            if log.exists() && std::fs::read_to_string(&log).is_ok_and(|text| !text.is_empty()) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(std::fs::read_to_string(&log).expect("log").trim(), file.to_string_lossy());

        assert_eq!(Chime::with(Some(file.clone()), None).play(), Some(file.as_path()));
        // A player that cannot start is no reason to stay silent.
        assert_eq!(Chime::with(Some(file.clone()), Some(dir.path().join("missing"))).play(), Some(file.as_path()));
        assert_eq!(Chime::with(None, None).play(), None);
    }

    #[test]
    fn prepares_a_chime_in_the_given_folder() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(Chime::prepare(dir.path()).file.is_some_and(|file| file.starts_with(dir.path())));
        assert!(Chime::prepare(&dir.path().join("missing")).file.is_none());
    }
}
