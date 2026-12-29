//! Notices when a session rings, whether or not anybody is attached.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use tokio::time::Instant;

use crate::backend::RungWindow;

/// Finds bells in a terminal's output.
///
/// The same byte also ends some control strings, such as a window title, where it makes no sound.
#[derive(Debug, Default)]
pub struct BellScanner(State);

#[derive(Debug, Default, Clone, Copy)]
enum State {
    #[default]
    Text,
    Escape,
    /// Inside a control string, up to BEL or `ESC \`.
    String,
    StringEscape,
}

impl BellScanner {
    /// Whether `bytes`, which continue what came before, ring the bell.
    pub fn rings(&mut self, bytes: &[u8]) -> bool {
        const BEL: u8 = 7;
        const CANCEL: u8 = 0x18;
        const SUBSTITUTE: u8 = 0x1a;
        const ESC: u8 = 0x1b;
        let mut rang = false;
        for &byte in bytes {
            rang |= byte == BEL && matches!(self.0, State::Text | State::Escape);
            self.0 = match (self.0, byte) {
                (State::Text | State::Escape, ESC) => State::Escape,
                // DCS, SOS, OSC, PM and APC.
                (State::Escape, b'P' | b'X' | b']' | b'^' | b'_') => State::String,
                (State::Text | State::Escape, _) => State::Text,
                (State::String | State::StringEscape, BEL | CANCEL | SUBSTITUTE) => State::Text,
                (State::String | State::StringEscape, ESC) => State::StringEscape,
                (State::StringEscape, b'\\') => State::Text,
                (State::String | State::StringEscape, _) => State::String,
            };
        }
        rang
    }
}

/// A hub passes on 30 bells and notices of a machine in an hour. One script in a loop leaves room
/// for the other sessions.
const NOTICES_PER_HOUR: usize = 15;

/// Decides which bells are worth reporting.
#[derive(Debug, Default)]
pub struct Bells {
    /// Sessions and windows whose bell is known already. `None` until the first look, which only
    /// learns what rang before this service started.
    known: Option<HashSet<(String, String)>>,
    /// When each session was last reported, and who saw it then.
    reported: HashMap<String, (Instant, Vec<String>)>,
    /// When each session sent words of its own in the last hour.
    notices: HashMap<String, Vec<Instant>>,
}

impl Bells {
    /// Takes the windows that are flagged now and returns the ones that were not before.
    pub fn newly_rung(&mut self, mut now: Vec<RungWindow>) -> Vec<RungWindow> {
        let key = |rung: &RungWindow| (rung.session.clone(), rung.window.clone());
        let known = self.known.replace(now.iter().map(key).collect());
        now.retain(|rung| known.as_ref().is_some_and(|known| !known.contains(&key(rung))));
        now
    }

    /// Whether to pass on words that `session` sent.
    pub fn takes_notice(&mut self, session: &str, now: Instant) -> bool {
        self.notices.retain(|_, sent| {
            sent.retain(|at| now.duration_since(*at) < Duration::from_secs(3600));
            !sent.is_empty()
        });
        let sent = self.notices.entry(session.to_owned()).or_default();
        let room = sent.len() < NOTICES_PER_HOUR;
        if room {
            sent.push(now);
        }
        room
    }

    /// Whether to report a bell of `session`. Some programs ring all the time, so one report per
    /// `quiet` is enough, unless other people are watching than last time: whoever has just looked
    /// away has not been told yet.
    pub fn should_report(
        &mut self,
        session: &str,
        seen_by: &[String],
        now: Instant,
        quiet: Duration,
    ) -> bool {
        self.reported.retain(|_, (at, _)| now.duration_since(*at) < quiet);
        if self.reported.get(session).is_some_and(|(_, seen)| seen == seen_by) {
            return false;
        }
        self.reported.insert(session.to_owned(), (now, seen_by.to_owned()));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_session_cannot_use_up_every_notice() {
        let (mut bells, start) = (Bells::default(), Instant::now());
        let passed = (0..100).filter(|_| bells.takes_notice("loop", start)).count();
        assert_eq!(passed, NOTICES_PER_HOUR);
        assert!(bells.takes_notice("other", start));
        assert!(bells.takes_notice("loop", start + Duration::from_secs(3600)));
    }

    #[test]
    fn tells_bells_from_the_ends_of_strings() {
        let rings = |parts: &[&[u8]]| {
            let mut scanner = BellScanner::default();
            parts.iter().filter(|part| scanner.rings(part)).count()
        };
        assert_eq!(rings(&[b"done\x07"]), 1);
        assert_eq!(rings(&[b"\x1b[31mred\x1b[0m\x07"]), 1);
        assert_eq!(rings(&[b"\x1b]0;title\x07"]), 0);
        assert_eq!(rings(&[b"\x1b]0;ti", b"tle\x07", b"\x07"]), 1);
        assert_eq!(rings(&[b"\x1b", b"]0;title\x1b", b"\\", b"\x07"]), 1);
        assert_eq!(rings(&[b"\x1bPdata\x1b\\plain"]), 0);
    }

    fn window(session: &str, window: &str) -> RungWindow {
        RungWindow { session: session.into(), window: window.into(), name: "name".into(), text: None }
    }

    #[test]
    fn reports_only_what_is_new() {
        let mut bells = Bells::default();
        assert!(bells.newly_rung(vec![window("a", "@1")]).is_empty(), "rang before the start");
        assert_eq!(bells.newly_rung(vec![window("a", "@1"), window("a", "@2")]), [window("a", "@2")]);
        assert!(bells.newly_rung(vec![window("a", "@2")]).is_empty());
        assert_eq!(
            bells.newly_rung(vec![window("a", "@1")]),
            [window("a", "@1")],
            "looked at, then rang again"
        );
    }

    #[test]
    fn one_noisy_session_is_reported_once_a_minute() {
        let (mut bells, start, quiet) = (Bells::default(), Instant::now(), Duration::from_secs(60));
        let me = ["me".to_owned()];
        assert!(bells.should_report("a", &me, start, quiet));
        assert!(!bells.should_report("a", &me, start, quiet));
        assert!(bells.should_report("a", &[], start, quiet), "nobody is watching any more");
        assert!(!bells.should_report("a", &[], start + quiet / 2, quiet));
        assert!(bells.should_report("b", &[], start, quiet));
        assert!(bells.should_report("a", &[], start + quiet, quiet));
    }
}
