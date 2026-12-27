//! Game mode: InputInSync pauses while a game runs.

use inputinsync_platform::{Game, GameChoice, GameNotice};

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
    fn a_late_button_does_nothing() {
        let mut watch = GameWatch::default();
        watch.choose(GameChoice::PauseOnce);
        assert_eq!(watch.paused_for(), None);
    }
}
