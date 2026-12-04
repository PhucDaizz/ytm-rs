//! The pictures while Automix mixes one song into the next, following the sound: the new
//! song's art and cover come in over as long as the two songs overlap, rather than the
//! theme's second or so, and turn over as the songs trade basses (see `audio::fade_word`).
//!
//! The cover holds the song being left's till the basses trade and turns over in a couple of
//! seconds around it: the cover being left swells a little as it fades and the new one
//! settles in from a little big. Behind them a soft glow swells as the next song comes up,
//! is brightest as the basses trade and fades with the song being left, its color going from
//! that song's to the next's. The background, slower, is half way at the trade. (A mix
//! without one, its songs' beats not lined up, turns over in its middle, all of it going
//! evenly.) The cover and glow run from when the song was asked for; the background from
//! when its new art is on show (it has nothing to move before that).

use std::time::{Duration, Instant};

use egui::{Color32, Pos2, Ui};

use super::{App, AUTOMIX_SECS};
use crate::backend::{self, Req};
use crate::model::Thumb;
use crate::theme;

/// How long before a song ends the next one's pictures are fetched, so they're there when
/// the mix starts rather than arriving during it.
const AHEAD: Duration = Duration::from_secs(40);

/// The next song's pictures, fetched ahead of the mix.
pub(super) struct ArtAhead {
    pub(super) key: String,
    /// For its cover to be loaded in the size it'll be shown at (Now playing does that).
    pub(super) thumbs: Vec<Thumb>,
    /// The background's art, once it has come.
    art: Option<crate::art::Art>,
}

/// Time is near enough to the end of the song to fetch the next one's pictures.
fn ahead_due(left: Option<Duration>) -> bool {
    left.is_some_and(|left| left <= AHEAD)
}

/// How much bigger than its place the cover coming in starts, and the cover going out ends.
const ZOOM: f32 = 0.09;
/// The glow's brightest, and how far it reaches at most past the cover's middle, in covers.
const AURA_PEAK: f32 = 0.46;
const AURA_REACH: f32 = 0.85;
const AURA_SWELL: f32 = 0.5;

/// How long the cover takes to turn over as the basses trade, in seconds, centered on it: a
/// turn, not a flash.
const COVER_TURN: f64 = 2.0;

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `t` seconds into a mix `len` long that turns over at `swap` (seconds; its middle without
/// one): how far through it is, 0 to 1, warped so the turn comes half way.
fn warped(t: f64, len: f64, swap: Option<f64>) -> f32 {
    let len = len.max(0.05);
    let turn = swap.map_or(0.5, |s| (s / len).clamp(0.1, 0.9));
    let x = (t / len).clamp(0.0, 1.0);
    (if x < turn { 0.5 * x / turn } else { 0.5 + 0.5 * (x - turn) / (1.0 - turn) }) as f32
}

/// The two covers `e` of the way through a mix (eased, 0 to 1): how plainly each shows and how
/// big, as a multiple of its place. The old swells and fades; the new settles from a little
/// big. Each is nearly solid while the other isn't, so the middle doesn't dip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Zoom {
    pub(super) old_alpha: f32,
    pub(super) old_scale: f32,
    pub(super) new_alpha: f32,
    pub(super) new_scale: f32,
}

pub(super) fn zoom(e: f32) -> Zoom {
    let e = e.clamp(0.0, 1.0);
    Zoom { old_alpha: 1.0 - smooth(0.3, 1.0, e), old_scale: 1.0 + ZOOM * e, new_alpha: smooth(0.0, 0.7, e), new_scale: 1.0 + ZOOM * (1.0 - e) }
}

/// The glow behind the covers `e` of the way through: how far it reaches (in covers, from the
/// cover's middle) and how bright. None of it at either end, so it never pops in or out.
fn aura_state(e: f32) -> (f32, f32) {
    // (sin of pi comes out a hair under zero in f32, and a power of that is NaN: held at 0.)
    let swell = (std::f32::consts::PI * e.clamp(0.0, 1.0)).sin().max(0.0);
    (AURA_REACH + AURA_SWELL * swell, (AURA_PEAK * swell.powf(0.8)).min(0.9))
}

/// A soft glow behind the cover at `center` (a square `side` across): a disc of the color,
/// fading out to nothing in two steps, so there's no edge to see. The color goes from `from`
/// to `to` as the mix goes (`e`).
pub(super) fn paint_aura(painter: &egui::Painter, center: Pos2, side: f32, from: Color32, to: Color32, e: f32) {
    let (reach, alpha) = aura_state(e);
    if alpha <= 0.002 {
        return;
    }
    const SEGMENTS: usize = 72;
    let color = theme::lerp_color(from, to, e);
    let (inner, outer) = (side * 0.2, side * reach);
    let mid = inner + (outer - inner) * 0.55;
    let rings = [(inner, alpha), (mid, alpha * 0.45), (outer, 0.0)];
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color.gamma_multiply(alpha));
    for (radius, a) in rings {
        for i in 0..SEGMENTS {
            let turn = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(center + egui::vec2(turn.cos(), turn.sin()) * radius, color.gamma_multiply(a));
        }
    }
    let at = |ring: usize, i: usize| (1 + ring * SEGMENTS + i % SEGMENTS) as u32;
    for i in 0..SEGMENTS {
        mesh.add_triangle(0, at(0, i), at(0, i + 1));
        for ring in 0..rings.len() - 1 {
            let (a, b, c, d) = (at(ring, i), at(ring, i + 1), at(ring + 1, i), at(ring + 1, i + 1));
            mesh.add_triangle(a, c, b);
            mesh.add_triangle(b, c, d);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// A mix the pictures follow. Armed when the next song is asked for, started once its art is
/// on show.
#[derive(Clone, Copy)]
pub(super) struct ArtMix {
    /// The generation of the song being mixed in.
    song: u64,
    armed: Instant,
    start: Option<f64>,
    /// The accent of the song being left, for the glow to start from.
    from: Option<Color32>,
}

impl ArtMix {
    pub(super) fn armed(song: u64) -> Self {
        log::debug!(target: "ytm_rs::audio", "mix art: armed for song {song}");
        Self { song, armed: Instant::now(), start: None, from: None }
    }

    pub(super) fn is_for(&self, song: u64) -> bool {
        self.song == song
    }

    /// The new art is on show, at `now`, the accent before it being `from`.
    pub(super) fn started(&mut self, now: f64, from: Color32) {
        if self.start.is_none() {
            log::debug!(target: "ytm_rs::audio", "mix art: background dissolve starts for song {}, {:?} after the song was asked for", self.song, self.armed.elapsed());
            self.from = Some(from);
        }
        self.start.get_or_insert(now);
    }

    /// How far the cover's dissolve has gone, eased 0 to 1, in a mix `len` seconds long from
    /// when the song was asked for: over `COVER_TURN` around the basses' trade `swap`, or over
    /// all of it without one. Its own clock, not the art's: a cover can't be left holding the
    /// old song's for want of a signal. None once it's over.
    fn cover_progress(&self, len: f64, swap: Option<f64>) -> Option<f32> {
        let t = self.armed.elapsed().as_secs_f64();
        let (from, over) = match swap {
            Some(s) => {
                let half = (COVER_TURN / 2.0).min(s).min(len - s).max(0.05);
                (s - half, 2.0 * half)
            }
            None => (0.0, len.max(0.05)),
        };
        let done = (t - from) / over;
        (done < 1.0).then(|| theme::ease_in_out(done.max(0.0) as f32))
    }

    /// How far the glow has gone, 0 to 1 (its brightest half way, as the basses trade). None
    /// once the mix is over.
    fn aura_progress(&self, len: f64, swap: Option<f64>) -> Option<f32> {
        let t = self.armed.elapsed().as_secs_f64();
        (t < len).then(|| warped(t, len, swap))
    }

    /// How far the background's dissolve has gone, from when the new art is on show: half way
    /// as the basses trade. None before that (it has nothing to move) and once it's over.
    fn art_progress(&self, now: f64, len: f64, swap: Option<f64>) -> Option<f32> {
        let t = now - self.start?;
        (t < len.max(0.05)).then(|| theme::ease_in_out(warped(t, len, swap)))
    }
}

impl App {
    /// How long the playing song is mixed in over, and when the basses trade (seconds), as the
    /// engine says: Automix's longest, and none, until it has started the song.
    fn mix_times(&self) -> (f64, Option<f64>) {
        self.audio.status.mix(self.generation).map_or((f64::from(AUTOMIX_SECS), None), |m| (m.len.as_secs_f64(), m.swap.map(|s| s.as_secs_f64())))
    }

    /// The mix into the playing song, if one is on.
    fn mixing(&self) -> Option<ArtMix> {
        self.mix.filter(|m| m.song == self.generation)
    }

    /// The cover's dissolve into the playing song, if one is on: how far it's gone.
    pub(super) fn mix_cover(&self) -> Option<f32> {
        let (len, swap) = self.mix_times();
        self.mixing()?.cover_progress(len, swap)
    }

    /// The glow behind the covers, if a mix is on: how far it's gone.
    pub(super) fn mix_aura(&self) -> Option<f32> {
        let (len, swap) = self.mix_times();
        self.mixing()?.aura_progress(len, swap)
    }

    /// The background's dissolve into the playing song's art, if one is on.
    pub(super) fn mix_art(&self, now: f64) -> Option<f32> {
        let (len, swap) = self.mix_times();
        self.mixing()?.art_progress(now, len, swap)
    }

    /// The colors the glow goes between: the song being left's accent, then the playing one's.
    pub(super) fn mix_colors(&self) -> (Color32, Color32) {
        (self.mix.and_then(|m| m.from).unwrap_or(self.accent), self.accent)
    }

    /// With Automix, once the song has `AHEAD` left, the next one's background art is asked for
    /// (and its cover starts loading, see `ahead`), so neither is late when the mix begins.
    pub(super) fn fetch_art_ahead(&mut self) {
        if !(self.crossfade && self.automix) {
            return;
        }
        let status = &self.audio.status;
        if !ahead_due(status.duration().map(|d| d.saturating_sub(status.position_smooth()))) {
            return;
        }
        let Some(next) = self.queue.upcoming() else { return };
        if self.current_id() == Some(next.id.as_str()) || self.ahead.as_ref().is_some_and(|a| a.key == next.id) {
            return;
        }
        let (key, url, thumbs) = (next.id.clone(), backend::art_url(next), next.thumbs.clone());
        log::debug!(target: "ytm_rs::audio", "mix art: fetching the next song's pictures ahead ({key})");
        self.ahead = Some(ArtAhead { key: key.clone(), thumbs, art: None });
        self.backend.request(Req::Art { key, url });
    }

    /// The art fetched ahead arrived for `key`: kept for when that song plays. False if it
    /// wasn't asked for.
    pub(super) fn keep_art_ahead(&mut self, key: &str, art: crate::art::Art) -> bool {
        match self.ahead.as_mut().filter(|a| a.key == key) {
            Some(ahead) => {
                ahead.art = Some(art);
                true
            }
            None => false,
        }
    }

    /// Whether the art for `key` is already here, fetched ahead (nothing to ask for).
    pub(super) fn has_art_ahead(&self, key: &str) -> bool {
        self.ahead.as_ref().is_some_and(|a| a.key == key && a.art.is_some())
    }

    /// Once the song whose art was fetched ahead is playing, it goes on show as a response
    /// would put it: the song's own cover and colours, with nothing waited for.
    pub(super) fn show_art_ahead(&mut self, now: f64) {
        let playing = self.ahead.as_ref().is_some_and(|a| self.current_id() == Some(a.key.as_str()));
        if !playing {
            return;
        }
        let Some(ahead) = self.ahead.take() else { return };
        // Not here yet: the response, whenever it comes, is the song's own as usual.
        let Some(art) = ahead.art else { return };
        log::debug!(target: "ytm_rs::audio", "mix art: showing the art fetched ahead for {}", ahead.key);
        self.art_uncovered = false;
        self.mini.cover_changed();
        self.track_art = Some(art);
        self.art_key = Some(ahead.key);
        self.show_cover_colours(now);
    }
}

/// While the cover dissolves: the pictures of the cover it's leaving, remembered from the
/// frames before the song changed. None when it isn't dissolving, or there's nothing to leave.
pub(super) fn leaving_cover(ui: &Ui, id: &str, thumbs: &[Thumb], dissolving: bool) -> Option<Vec<Thumb>> {
    #[derive(Clone)]
    struct Seen {
        id: String,
        thumbs: Vec<Thumb>,
        old: Vec<Thumb>,
    }
    let key = egui::Id::unique("mix-cover");
    let mut seen = ui.ctx().data(|d| d.get_temp::<Seen>(key)).unwrap_or_else(|| Seen { id: id.to_owned(), thumbs: thumbs.to_vec(), old: Vec::new() });
    let mut changed = false;
    if seen.id != id {
        seen = Seen { id: id.to_owned(), thumbs: thumbs.to_vec(), old: seen.thumbs };
        changed = true;
    }
    if !dissolving && !seen.old.is_empty() {
        seen.old.clear();
        changed = true;
    }
    if changed {
        ui.ctx().data_mut(|d| d.insert_temp(key, seen.clone()));
    }
    (!seen.old.is_empty()).then_some(seen.old)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mix asked for `secs` ago.
    fn asked(secs: f64) -> ArtMix {
        let mut mix = ArtMix::armed(7);
        mix.armed = Instant::now().checked_sub(Duration::from_secs_f64(secs)).unwrap();
        mix
    }

    #[test]
    fn the_cover_turns_over_as_the_basses_trade() {
        // A 10 s mix whose basses trade 6 s in: the cover being left is all there is till 5 s,
        // half way at 6, gone by 7.
        assert_eq!(asked(4.0).cover_progress(10.0, Some(6.0)), Some(0.0));
        let half = asked(6.0).cover_progress(10.0, Some(6.0)).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        assert_eq!(asked(7.1).cover_progress(10.0, Some(6.0)), None);
        // A trade close to the start: the turn is cut to fit, still half way at it.
        let early = asked(0.5).cover_progress(10.0, Some(0.5)).unwrap();
        assert!((early - 0.5).abs() < 0.02, "{early}");
    }

    #[test]
    fn the_glow_and_the_background_are_half_way_as_the_basses_trade() {
        let glow = |t: f64| asked(t).aura_progress(10.0, Some(6.0));
        // Brightest (half way) at the trade, 6 s into 10, not at 5.
        assert!((glow(6.0).unwrap() - 0.5).abs() < 0.01);
        assert!((glow(3.0).unwrap() - 0.25).abs() < 0.01);
        assert!((glow(8.0).unwrap() - 0.75).abs() < 0.01);
        assert_eq!(glow(10.1), None);
        // Without a trade: evenly.
        assert!((asked(5.0).aura_progress(10.0, None).unwrap() - 0.5).abs() < 0.01);
        let mut mix = ArtMix::armed(7);
        mix.started(10.0, Color32::RED);
        assert!((mix.art_progress(16.0, 10.0, Some(6.0)).unwrap() - 0.5).abs() < 1e-6);
        // From start to end, only ever forward.
        let steps: Vec<f32> = (0..=40).map(|i| warped(i as f64 / 4.0, 10.0, Some(6.0))).collect();
        assert!(steps[0] == 0.0 && steps[40] == 1.0 && steps.windows(2).all(|w| w[0] <= w[1]), "{steps:?}");
    }

    #[test]
    fn the_cover_being_left_swells_and_fades_and_the_new_one_settles_in() {
        let start = zoom(0.0);
        assert_eq!(start, Zoom { old_alpha: 1.0, old_scale: 1.0, new_alpha: 0.0, new_scale: 1.0 + ZOOM });
        let end = zoom(1.0);
        assert_eq!(end, Zoom { old_alpha: 0.0, old_scale: 1.0 + ZOOM, new_alpha: 1.0, new_scale: 1.0 });
        // Out of range is held to the ends.
        assert_eq!(zoom(-3.0), start);
        assert_eq!(zoom(9.0), end);
        // The old only fades, the new only comes up, and the two together always cover what's
        // behind them (the new over the old): the middle doesn't dip to the background.
        let steps: Vec<Zoom> = (0..=20).map(|i| zoom(i as f32 / 20.0)).collect();
        assert!(steps.windows(2).all(|w| w[0].old_alpha >= w[1].old_alpha && w[0].new_alpha <= w[1].new_alpha));
        let covered = |z: &Zoom| 1.0 - (1.0 - z.old_alpha) * (1.0 - z.new_alpha);
        assert!(steps.iter().all(|z| covered(z) > 0.95), "{:?}", steps.iter().map(covered).collect::<Vec<_>>());
    }

    #[test]
    fn the_glow_swells_in_the_middle_and_is_nothing_at_either_end() {
        let (_, start) = aura_state(0.0);
        let (_, end) = aura_state(1.0);
        assert!(start.abs() < 1e-6 && end.abs() < 1e-5, "{start} {end}");
        let (reach, peak) = aura_state(0.5);
        assert!((peak - AURA_PEAK).abs() < 1e-5, "{peak}");
        assert!((reach - (AURA_REACH + AURA_SWELL)).abs() < 1e-5, "{reach}");
        // Up to the middle and down after it.
        let alphas: Vec<f32> = (0..=20).map(|i| aura_state(i as f32 / 20.0).1).collect();
        assert!(alphas[..=10].windows(2).all(|w| w[0] <= w[1]) && alphas[10..].windows(2).all(|w| w[0] >= w[1]), "{alphas:?}");
    }

    #[test]
    fn the_cover_runs_from_when_the_song_was_asked_for_even_if_no_art_comes() {
        let at_start = ArtMix::armed(7).cover_progress(10.0, None).unwrap();
        assert!(at_start < 0.001, "{at_start}");
        let half = asked(5.0).cover_progress(10.0, None).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        // Over once the mix is: asked for 11 s ago, a 10 s mix is done.
        assert_eq!(asked(11.0).cover_progress(10.0, None), None);
        // Never started: the background has nothing to move.
        assert_eq!(ArtMix::armed(7).art_progress(100.0, 10.0, None), None);
    }

    #[test]
    fn the_background_runs_from_when_the_new_art_is_on_show() {
        let mut mix = ArtMix::armed(7);
        mix.started(10.0, Color32::RED);
        // Starting again doesn't move it, nor the color it started from.
        mix.started(14.0, Color32::BLUE);
        assert_eq!(mix.from, Some(Color32::RED));
        assert_eq!(mix.art_progress(10.0, 10.0, None), Some(0.0));
        let half = mix.art_progress(15.0, 10.0, None).unwrap();
        assert!((half - 0.5).abs() < 1e-6, "{half}");
        let late = mix.art_progress(19.9, 10.0, None).unwrap();
        assert!(late > 0.99 && late < 1.0, "{late}");
        assert_eq!(mix.art_progress(20.0, 10.0, None), None);
        // The engine shortening the mix (a 6 s one, not Automix's longest) brings the end in.
        assert_eq!(mix.art_progress(16.1, 6.0, None), None);
    }

    #[test]
    fn the_next_songs_pictures_are_fetched_with_forty_seconds_left() {
        assert!(!ahead_due(None));
        assert!(!ahead_due(Some(Duration::from_secs(41))));
        assert!(ahead_due(Some(Duration::from_secs(40))));
        assert!(ahead_due(Some(Duration::from_secs(3))));
    }
}
