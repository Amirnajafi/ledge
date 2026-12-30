//! Who is talking: groups voice prints (speaker embeddings) as they arrive. The first voice on the
//! microphone is "Me"; every other voice gets the next "Speaker N".

use super::engine::Source;

/// Cosine similarity from which two voice prints count as the same person. Tuned on
/// NVIDIA TitaNet small: the same person scores 0.64 and up, different people up to 0.47 (0.57 for two
/// very similar synthetic voices).
const SAME: f32 = 0.58;
/// Short utterances ("yes", "right") give shaky prints: don't start a new speaker from one.
const MIN_NEW_SECS: f64 = 1.5;
/// ...but the closest known voice, if it is at least this close, beats "whoever spoke last".
const LIKELY: f32 = 0.35;
/// Middling utterances only start a new speaker when they resemble nobody.
const SURE_SECS: f64 = 3.5;
const RESEMBLES: f32 = 0.42;

struct Voice {
    sum: Vec<f32>,
    label: String,
}

#[derive(Default)]
pub struct Speakers {
    voices: Vec<Voice>,
    numbered: usize,
    has_me: bool,
    last: [Option<usize>; 2],
}

fn unit(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter().map(|x| x / n).collect()
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    unit(a).iter().zip(unit(b)).map(|(x, y)| x * y).sum()
}

impl Speakers {
    fn best(&self, print: &[f32]) -> Option<(usize, f32)> {
        self.voices.iter().map(|v| cosine(&v.sum, print)).enumerate().max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Label for a finished utterance; learns from it.
    pub fn assign(&mut self, source: Source, print: Option<&[f32]>, secs: f64) -> String {
        let best = print.and_then(|p| self.best(p));
        let i = match (best, print) {
            (Some((i, score)), Some(p)) if score >= SAME => {
                if secs >= MIN_NEW_SECS {
                    self.voices[i].sum.iter_mut().zip(unit(p)).for_each(|(s, x)| *s += x);
                }
                i
            }
            (Some((i, score)), _) if secs < MIN_NEW_SECS && score >= LIKELY => i,
            (Some((i, score)), _) if secs < SURE_SECS && score >= RESEMBLES => i,
            _ => match (self.last[source as usize], print) {
                (Some(i), _) if secs < MIN_NEW_SECS => i,
                (Some(i), None) => i,
                (_, p) => self.add(source, p),
            },
        };
        self.last[source as usize] = Some(i);
        self.voices[i].label.clone()
    }

    /// Best guess while someone is still talking; changes nothing.
    pub fn guess(&self, source: Source, print: Option<&[f32]>) -> String {
        match print.and_then(|p| self.best(p)) {
            Some((i, score)) if score >= SAME => self.voices[i].label.clone(),
            _ => self.last[source as usize].map(|i| self.voices[i].label.clone()).unwrap_or_default(),
        }
    }

    fn add(&mut self, source: Source, print: Option<&[f32]>) -> usize {
        let label = if source == Source::Mic && !self.has_me {
            self.has_me = true;
            "Me".to_string()
        } else {
            self.numbered += 1;
            format!("Speaker {}", self.numbered)
        };
        self.voices.push(Voice { sum: print.map(unit).unwrap_or_default(), label });
        self.voices.len() - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_are_told_apart_and_recognised_again() {
        let (a, b, me) = ([1.0, 0.1, 0.0], [0.0, 1.0, 0.1], [0.1, 0.0, 1.0]);
        let mut s = Speakers::default();
        assert_eq!(s.assign(Source::System, Some(&a), 3.0), "Speaker 1");
        assert_eq!(s.assign(Source::System, Some(&b), 3.0), "Speaker 2");
        assert_eq!(s.assign(Source::Mic, Some(&me), 3.0), "Me");
        assert_eq!(s.assign(Source::System, Some(&[0.9, 0.2, 0.0]), 3.0), "Speaker 1");
        // too short to be a new person: stays with whoever spoke last there
        assert_eq!(s.assign(Source::System, Some(&[-1.0, 0.0, 0.0]), 0.6), "Speaker 1");
        assert_eq!(s.assign(Source::System, None, 0.3), "Speaker 1");
        // a second person at the same microphone
        assert_eq!(s.assign(Source::Mic, Some(&[-1.0, 0.0, 0.0]), 3.0), "Speaker 3");
        assert_eq!(s.guess(Source::System, Some(&b)), "Speaker 2");
    }
}
