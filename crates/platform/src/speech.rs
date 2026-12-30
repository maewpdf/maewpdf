//! Reading text out loud with the voices the operating system has (MaewPDF). Windows only so far:
//! elsewhere every call says so. Nothing leaves the machine: the voices are the installed ones.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// A voice installed on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    /// "Microsoft Pattara".
    pub name: String,
    /// "th-TH".
    pub language: String,
}

impl Voice {
    /// Whether it speaks `language` ("th", or "en-US").
    pub fn speaks(&self, language: &str) -> bool {
        let own = self.language.to_ascii_lowercase();
        let asked = language.to_ascii_lowercase();
        own == asked || own.split('-').next() == Some(asked.as_str())
    }
}

/// The slowest and fastest reading, 1 being the voice's own speed.
pub const RATES: std::ops::RangeInclusive<f64> = 0.5..=2.0;

fn valid_rate(rate: f64) -> f64 {
    if rate.is_finite() { rate.clamp(*RATES.start(), *RATES.end()) } else { 1.0 }
}

/// What the reader's buttons say to the thread that is speaking.
#[derive(Debug)]
pub struct Control {
    stop: AtomicBool,
    paused: AtomicBool,
    rate: AtomicU64,
}

impl Control {
    pub fn new(rate: f64) -> Self {
        Self { stop: AtomicBool::new(false), paused: AtomicBool::new(false), rate: AtomicU64::new(valid_rate(rate).to_bits()) }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// The speed the next passage is read at.
    pub fn set_rate(&self, rate: f64) {
        self.rate.store(valid_rate(rate).to_bits(), Ordering::Relaxed);
    }

    pub fn rate(&self) -> f64 {
        valid_rate(f64::from_bits(self.rate.load(Ordering::Relaxed)))
    }
}

#[cfg(windows)]
mod system {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::time::Duration;

    use windows::Foundation::TypedEventHandler;
    use windows::Media::Core::MediaSource;
    use windows::Media::Playback::MediaPlayer;
    use windows::Media::SpeechSynthesis::{SpeechSynthesisStream, SpeechSynthesizer};
    use windows::Storage::Streams::DataReader;
    use windows::core::HSTRING;

    use super::{Control, Voice, valid_rate};

    pub const AVAILABLE: bool = true;

    fn why(e: windows::core::Error) -> String {
        let said = e.message();
        if said.trim().is_empty() { format!("Windows speech failed ({:?})", e.code()) } else { said }
    }

    pub fn voices() -> Result<Vec<Voice>, String> {
        let all = SpeechSynthesizer::AllVoices().map_err(why)?;
        let mut out = Vec::new();
        for i in 0..all.Size().map_err(why)? {
            let v = all.GetAt(i).map_err(why)?;
            out.push(Voice { name: v.DisplayName().map_err(why)?.to_string(), language: v.Language().map_err(why)?.to_string() });
        }
        Ok(out)
    }

    fn synthesize(text: &str, voice: &Voice, rate: f64) -> Result<SpeechSynthesisStream, String> {
        let synthesizer = SpeechSynthesizer::new().map_err(why)?;
        let all = SpeechSynthesizer::AllVoices().map_err(why)?;
        let mut found = false;
        for i in 0..all.Size().map_err(why)? {
            let v = all.GetAt(i).map_err(why)?;
            if v.DisplayName().map_err(why)? == voice.name.as_str() {
                synthesizer.SetVoice(&v).map_err(why)?;
                found = true;
                break;
            }
        }
        if !found {
            return Err(format!("the voice {} is not installed", voice.name));
        }
        synthesizer.Options().and_then(|o| o.SetSpeakingRate(valid_rate(rate))).map_err(why)?;
        synthesizer.SynthesizeTextToStreamAsync(&HSTRING::from(text)).and_then(|work| work.join()).map_err(why)
    }

    pub fn wav(text: &str, voice: &Voice, rate: f64) -> Result<Vec<u8>, String> {
        let stream = synthesize(text, voice, rate)?;
        let size = u32::try_from(stream.Size().map_err(why)?).map_err(|_| "the speech is too long".to_owned())?;
        let reader = stream.GetInputStreamAt(0).and_then(|input| DataReader::CreateDataReader(&input)).map_err(why)?;
        let read = reader.LoadAsync(size).and_then(|work| work.join()).map_err(why)?;
        let mut bytes = vec![0; read as usize];
        reader.ReadBytes(&mut bytes).map_err(why)?;
        Ok(bytes)
    }

    pub fn say(text: &str, voice: &Voice, control: &Control) -> Result<(), String> {
        const PLAYING: u8 = 0;
        const ENDED: u8 = 1;
        const FAILED: u8 = 2;
        let stream = synthesize(text, voice, control.rate())?;
        let kind = stream.ContentType().map_err(why)?;
        let source = MediaSource::CreateFromStream(&stream, &kind).map_err(why)?;
        let player = MediaPlayer::new().map_err(why)?;
        let state = Arc::new(AtomicU8::new(PLAYING));
        let (ended, failed) = (state.clone(), state.clone());
        player
            .MediaEnded(&TypedEventHandler::new(move |_, _| {
                ended.store(ENDED, Ordering::Relaxed);
                Ok(())
            }))
            .map_err(why)?;
        player
            .MediaFailed(&TypedEventHandler::new(move |_, _| {
                failed.store(FAILED, Ordering::Relaxed);
                Ok(())
            }))
            .map_err(why)?;
        player.SetSource(&source).map_err(why)?;
        let mut paused = control.paused();
        if !paused {
            player.Play().map_err(why)?;
        }
        let outcome = loop {
            match state.load(Ordering::Relaxed) {
                ENDED => break Ok(()),
                FAILED => break Err("the speech could not be played; check the sound output".to_owned()),
                _ => {}
            }
            if control.stopped() {
                break Ok(());
            }
            if control.paused() != paused {
                paused = !paused;
                if let Err(e) = if paused { player.Pause() } else { player.Play() } {
                    break Err(why(e));
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        // Silent at once, whatever is still queued.
        let _ = player.Pause();
        let _ = player.Close();
        outcome
    }
}

#[cfg(not(windows))]
mod system {
    use super::{Control, Voice};

    pub const AVAILABLE: bool = false;
    const WHY: &str = "reading out loud works on Windows only for now";

    pub fn voices() -> Result<Vec<Voice>, String> {
        Err(WHY.into())
    }

    pub fn wav(_: &str, _: &Voice, _: f64) -> Result<Vec<u8>, String> {
        Err(WHY.into())
    }

    pub fn say(_: &str, _: &Voice, _: &Control) -> Result<(), String> {
        Err(WHY.into())
    }
}

/// Whether this build can speak.
pub const AVAILABLE: bool = system::AVAILABLE;

/// The voices installed on this computer.
pub fn voices() -> Result<Vec<Voice>, String> {
    system::voices()
}

/// `text` spoken by `voice`, as a WAV file.
pub fn wav(text: &str, voice: &Voice, rate: f64) -> Result<Vec<u8>, String> {
    system::wav(text, voice, rate)
}

/// Speak `text` and return when it is over, or `control` says stop. Call it on a thread of its own.
pub fn say(text: &str, voice: &Voice, control: &Control) -> Result<(), String> {
    system::say(text, voice, control)
}

/// The voice for `language`: the one named `chosen` when it speaks it, else the first that does.
pub fn voice_for<'a>(voices: &'a [Voice], language: &str, chosen: &str) -> Option<&'a Voice> {
    let mut able = voices.iter().filter(|v| v.speaks(language));
    able.clone().find(|v| v.name == chosen).or_else(|| able.next())
}

/// The `fmt ` and `data` chunks of a WAV file.
fn wav_parts(file: &[u8]) -> Option<(&[u8], &[u8])> {
    if file.get(..4)? != b"RIFF" || file.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut format) = (12usize, None);
    loop {
        let name = file.get(at..at.checked_add(4)?)?;
        let size = file.get(at.checked_add(4)?..at.checked_add(8)?)?;
        let size = u32::from_le_bytes(size.try_into().ok()?) as usize;
        let start = at.checked_add(8)?;
        let end = start.checked_add(size)?;
        match name {
            b"fmt " => format = Some(file.get(start..end)?),
            // A stream's writer may leave the size open: then the data runs to the end.
            b"data" => return Some((format?, file.get(start..end.min(file.len()))?)),
            _ => {}
        }
        at = end.checked_add(size % 2)?;
    }
}

/// Several WAV files of one format, one after the other.
pub fn join_wavs(files: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let mut format: Option<&[u8]> = None;
    let mut sound = Vec::new();
    for file in files {
        let (f, data) = wav_parts(file).ok_or("the speech is not a WAV file")?;
        if format.is_some_and(|first| first != f) {
            return Err("the voices record in different formats; read the languages one at a time".into());
        }
        format = Some(f);
        sound.extend_from_slice(data);
    }
    let format = format.ok_or("there is nothing to say")?;
    let size = |n: usize| u32::try_from(n).map(u32::to_le_bytes).map_err(|_| "the speech is too long for one file".to_owned());
    let mut out = Vec::with_capacity(sound.len() + format.len() + 28);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&size(sound.len().saturating_add(format.len()).saturating_add(20))?);
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&size(format.len())?);
    out.extend_from_slice(format);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size(sound.len())?);
    out.extend_from_slice(&sound);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(format: &[u8; 16], data: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
        out.extend_from_slice(format);
        out.extend_from_slice(b"LIST\x02\0\0\0xxdata");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn recordings_of_one_format_are_joined_and_damaged_ones_refused() {
        let joined = join_wavs(&[sound(&[1; 16], b"ab"), sound(&[1; 16], b"cd")]).unwrap();
        assert_eq!(wav_parts(&joined), Some((&[1u8; 16][..], &b"abcd"[..])));
        assert_eq!(u32::from_le_bytes(joined[4..8].try_into().unwrap()) as usize, joined.len() - 8);
        assert!(join_wavs(&[sound(&[1; 16], b"ab"), sound(&[2; 16], b"cd")]).is_err());
        assert!(join_wavs(&[]).is_err());
        let whole = sound(&[1; 16], b"abcdef");
        for cut in 0..whole.len() - 6 {
            assert!(join_wavs(&[whole[..cut].to_vec()]).is_err(), "cut at {cut}");
        }
        let mut endless = whole;
        endless[42 + 8 - 4..42 + 8].copy_from_slice(&[0xFF; 4]);
        let _ = join_wavs(&[endless]);
    }

    #[test]
    fn a_voice_is_picked_by_language_and_choice() {
        let voice = |name: &str, language: &str| Voice { name: name.into(), language: language.into() };
        let all = [voice("David", "en-US"), voice("Pattara", "th-TH"), voice("Zira", "en-US")];
        assert_eq!(voice_for(&all, "th", "").map(|v| v.name.as_str()), Some("Pattara"));
        assert_eq!(voice_for(&all, "en", "Zira").map(|v| v.name.as_str()), Some("Zira"));
        assert_eq!(voice_for(&all, "en", "Pattara").map(|v| v.name.as_str()), Some("David"), "a Thai voice is no choice for English");
        assert_eq!(voice_for(&all, "ja", ""), None);
        let c = Control::new(f64::NAN);
        assert_eq!(c.rate(), 1.0);
        c.set_rate(9.0);
        assert_eq!(c.rate(), 2.0);
    }

    /// The real voices, where there are any (a machine without one has nothing to check).
    #[cfg(windows)]
    #[test]
    fn an_installed_voice_records_speech() {
        let all = voices().unwrap_or_default();
        let Some(voice) = all.first() else { return };
        let text = if voice.speaks("th") { "สวัสดี" } else { "Hello" };
        let file = wav(text, voice, 1.0).unwrap();
        assert!(wav_parts(&file).is_some_and(|(_, data)| data.len() > 4000), "{} bytes", file.len());
        let nobody = Voice { name: "nobody".into(), language: "xx".into() };
        assert!(wav(text, &nobody, 1.0).is_err());
    }
}
