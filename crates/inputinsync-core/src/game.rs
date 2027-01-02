//! Game mode: InputInSync pauses while a game runs, here or on a paired computer.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use inputinsync_platform::{Game, GameChoice, GameNotice};

/// A peer's game is forgotten when it has not been reported for this long.
const PEER_LEASE: Duration = Duration::from_secs(10);

/// Whether a peer's Game mode switch, as `(on, rev)`, replaces this one. The
/// newer change wins; of two equally new ones, on wins.
pub(crate) fn supersedes(theirs: (bool, u64), mine: (bool, u64)) -> bool {
    theirs.1 > mine.1 || (theirs.1 == mine.1 && theirs.0 && !mine.0)
}

/// The games that paired computers say they are paused for.
#[derive(Debug, Default)]
pub(crate) struct PeerGames(BTreeMap<String, (String, Instant)>);

impl PeerGames {
    /// Takes what a peer says now; `None` means it is not paused for a game.
    pub fn report(&mut self, peer_id: &str, game: Option<String>, now: Instant) {
        match game {
            Some(game) => self.0.insert(peer_id.into(), (game, now)),
            None => self.0.remove(peer_id),
        };
    }

    /// Drops peers that are no longer connected or have gone quiet.
    pub fn expire(&mut self, now: Instant, connected: impl Fn(&str) -> bool) {
        self.0.retain(|id, (_, heard)| {
            connected(id) && now.saturating_duration_since(*heard) < PEER_LEASE
        });
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// One peer and its game, if any peer is playing.
    pub fn first(&self) -> Option<(&str, &str)> {
        let (id, (game, _)) = self.0.iter().next()?;
        Some((id, game))
    }
}

/// Checks that must miss a game before it counts as closed, so that one that
/// restarts itself does not resume in between.
const GONE_AFTER: u8 = 3;

/// The game being played, and whether it has paused InputInSync.
#[derive(Debug, Default)]
pub(crate) struct GameWatch {
    current: Option<Game>,
    misses: u8,
    paused: bool,
}

impl GameWatch {
    /// The game that InputInSync is paused for.
    pub fn paused_for(&self) -> Option<&str> {
        let game = self.current.as_ref().filter(|_| self.paused)?;
        Some(&game.name)
    }

    /// Takes the games running now, and asks about one that has just started.
    pub fn observe(&mut self, running: &[Game]) -> Option<GameNotice> {
        if let Some(current) = &self.current {
            if running.iter().any(|g| g.id == current.id) {
                self.misses = 0;
                return None;
            }
            self.misses += 1;
            if self.misses < GONE_AFTER {
                return None;
            }
            *self = Self::default();
        }
        let game = running.first()?;
        self.current = Some(game.clone());
        Some(GameNotice::Ask(game.name.clone()))
    }

    /// A button on the notification. Nothing happens once the game has closed.
    pub fn choose(&mut self, choice: GameChoice) {
        if self.current.is_some() && choice == GameChoice::PauseOnce {
            self.paused = true;
        }
    }

    /// Ends a pause; the game is not asked about again while it runs.
    pub fn resume(&mut self) {
        self.paused = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str) -> Game {
        Game {
            id: name.into(),
            name: name.into(),
        }
    }

    #[test]
    fn it_asks_once_and_pauses_only_if_told() {
        let mut watch = GameWatch::default();
        let asked = watch.observe(&[game("A")]);
        assert_eq!(asked, Some(GameNotice::Ask("A".into())));
        assert_eq!(watch.paused_for(), None);
        assert_eq!(watch.observe(&[game("A")]), None);
        watch.choose(GameChoice::PauseOnce);
        assert_eq!(watch.paused_for(), Some("A"));
    }

    #[test]
    fn a_pause_lasts_until_the_game_closes() {
        let mut watch = GameWatch::default();
        watch.observe(&[game("A")]);
        watch.choose(GameChoice::PauseOnce);
        watch.observe(&[]);
        watch.observe(&[]);
        assert_eq!(watch.paused_for(), Some("A"));
        watch.observe(&[]);
        assert_eq!(watch.paused_for(), None);
    }

    #[test]
    fn resuming_lasts_until_that_game_closes() {
        let mut watch = GameWatch::default();
        watch.observe(&[game("A")]);
        watch.choose(GameChoice::PauseOnce);
        watch.resume();
        assert_eq!(watch.observe(&[game("A")]), None);
        assert_eq!(watch.paused_for(), None);
    }

    #[test]
    fn the_newest_switch_wins_and_on_wins_a_tie() {
        assert!(supersedes((false, 2), (true, 1)));
        assert!(!supersedes((false, 1), (true, 2)));
        assert!(supersedes((true, 0), (false, 0)));
        assert!(!supersedes((false, 0), (true, 0)));
        assert!(!supersedes((true, 4), (true, 4)));
    }

    #[test]
    fn a_peer_game_lasts_while_it_is_reported() {
        let start = Instant::now();
        let mut peers = PeerGames::default();
        peers.report("pc", Some("A".into()), start);
        peers.expire(start + PEER_LEASE / 2, |_| true);
        assert_eq!(peers.first(), Some(("pc", "A")));
        peers.expire(start + PEER_LEASE, |_| true);
        assert_eq!(peers.first(), None);
    }

    #[test]
    fn a_peer_game_ends_when_reported_over_or_disconnected() {
        let now = Instant::now();
        let mut peers = PeerGames::default();
        peers.report("pc", Some("A".into()), now);
        peers.report("pc", None, now);
        assert_eq!(peers.first(), None);
        peers.report("pc", Some("A".into()), now);
        peers.expire(now, |_| false);
        assert_eq!(peers.first(), None);
    }

    #[test]
    fn a_late_button_does_nothing() {
        let mut watch = GameWatch::default();
        watch.choose(GameChoice::PauseOnce);
        assert_eq!(watch.paused_for(), None);
    }
}
