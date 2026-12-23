//! What the mod does, independent of the game's memory and of drawing.

use crate::config::MapConfig;
use crate::route::{MapPosition, Route};
use std::time::{Duration, Instant};
use tracing::{info, warn};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub deaths: u32,
    pub play_time_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkerTarget {
    pub position: MapPosition,
    pub label: Label,
    /// The marker disappears once this event flag is set.
    pub hide_flag: u32,
}

/// A text id of the game, so labels are in the player's language.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Label {
    Character(i32),
    Place(i32),
}

/// The parts of the game the mod uses. `None` means "not available right now".
pub trait GameLink: Send + Sync {
    fn stats(&self) -> Option<Stats>;
    fn flag(&self, id: u32) -> Option<bool>;
    /// Switches an event flag, and returns whether that worked.
    fn set_flag(&self, id: u32, on: bool) -> bool;
    fn owns_dlc(&self) -> Option<bool>;
    /// Where the player is. `None` if that is not known.
    fn player(&self) -> Option<MapPosition>;
    /// The game's id for the region the player is in. Only good in the open world.
    fn region(&self) -> Option<u32>;
    /// Whether a boss health bar is on screen.
    fn boss_health_bar(&self) -> Option<bool>;
    /// Says where the blue beacon belongs. Without `may_place`, a missing one stays missing.
    fn show_beacon(&self, place: Option<MapPosition>, may_place: bool);
    /// Moves the markers on the world map, or removes them. Returns whether that worked.
    fn show_markers(&mut self, boss: Option<MarkerTarget>, entrance: Option<MarkerTarget>) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    ToggleHud,
    ToggleList,
    NextTarget,
    /// Back to the first boss that is left in the route.
    ResetTarget,
    UnlockMap,
}

/// Every map piece in WorldMapPieceParam, then the switch for the underground layer.
const BASE_MAP_FLAGS: &[u32] = &[
    62000, 62004, 62005, 62006, 62007, 62008, 62009, 62010, 62011, 62012, 62020, 62021, 62022, 62030, 62031, 62032,
    62040, 62041, 62050, 62051, 62052, 62053, 62060, 62061, 62062, 62063, 62064, 62065, 82001,
];
/// The same for the Realm of Shadow.
const DLC_MAP_FLAGS: &[u32] = &[62002, 62080, 62081, 62082, 62083, 62084, 82002];

/// The game's scripts answer each new map piece 62xxx with the flag 63xxx, and the map then shows
/// a message for it. Pieces without a message never get that flag.
const MAP_MESSAGE: u32 = 1000;

const REFRESH: Duration = Duration::from_millis(250);
/// In-game time stops in menus outside the world and on loading screens.
const IDLE_AFTER: Duration = Duration::from_secs(3);
/// Health bars vanish for a moment between the phases of some bosses.
const FIGHT_ENDS_AFTER: Duration = Duration::from_secs(4);
const CONFIRM_WITHIN: Duration = Duration::from_secs(5);
/// The clock ticks in small steps. A bigger one is a character being loaded, not time passing.
const LONGEST_TICK_MS: u32 = 10_000;
/// How long the player has to be in another region before it counts, so that nothing jumps around
/// on a border.
const REGION_AFTER: Duration = Duration::from_secs(3);
const MESSAGE_FOR: Duration = Duration::from_secs(6);

pub struct App {
    pub route: Route,
    pub stats: Stats,
    pub defeated: Vec<bool>,
    /// The boss the marker points at.
    pub target: Option<usize>,
    /// The stage whose region the player is in.
    pub region: Option<usize>,
    /// Another region, and since when the player is there.
    next_region: Option<(usize, Instant)>,
    pub show_hud: bool,
    pub show_list: bool,
    pub marker_works: bool,
    game: Box<dyn GameLink>,
    map: MapConfig,
    dlc: bool,
    /// Chosen by hand. Overrides the route until that boss is dead.
    chosen: Option<usize>,
    marked: Option<Option<usize>>,
    last_refresh: Option<Instant>,
    time_moved: Option<Instant>,
    boss_seen: Option<Instant>,
    unlock_asked: Option<Instant>,
    /// Messages about unlocked map pieces that the game has yet to queue.
    unwanted_messages: Vec<u32>,
    message: Option<(String, Instant)>,
}

impl App {
    pub fn new(route: Route, game: Box<dyn GameLink>, show_hud: bool, map: MapConfig) -> Self {
        Self {
            defeated: vec![false; route.bosses.len()],
            route,
            stats: Stats::default(),
            target: None,
            region: None,
            next_region: None,
            show_hud,
            show_list: false,
            marker_works: true,
            game,
            map,
            dlc: true,
            chosen: None,
            marked: None,
            last_refresh: None,
            time_moved: None,
            boss_seen: None,
            unlock_asked: None,
            unwanted_messages: Vec::new(),
            message: None,
        }
    }

    /// True while a character is in the world, judged by the in-game time moving.
    pub fn in_world(&self, now: Instant) -> bool {
        self.time_moved.is_some_and(|t| now - t < IDLE_AFTER)
    }

    /// True during a boss fight, and for a moment after it.
    pub fn in_boss_fight(&self, now: Instant) -> bool {
        self.boss_seen.is_some_and(|t| now - t < FIGHT_ENDS_AFTER)
    }

    pub fn message(&self, now: Instant) -> Option<&str> {
        self.message.as_ref().filter(|(_, t)| now - *t < MESSAGE_FOR).map(|(m, _)| m.as_str())
    }

    pub fn tick(&mut self, now: Instant) {
        if self.last_refresh.is_some_and(|t| now - t < REFRESH) {
            return;
        }
        let first = self.last_refresh.replace(now).is_none();
        let Some(stats) = self.game.stats() else { return };
        // The clock only goes back when another save or character is loaded.
        if stats.play_time_ms < self.stats.play_time_ms {
            self.chosen = None;
            self.region = None;
            self.unwanted_messages.clear();
        }
        let passed = stats.play_time_ms.saturating_sub(self.stats.play_time_ms);
        if (1..=LONGEST_TICK_MS).contains(&passed) && !first {
            if !self.in_world(now) {
                info!("in the world: {stats:?}");
            }
            self.time_moved = Some(now);
        }
        self.stats = stats;
        if !self.in_world(now) {
            return;
        }

        if self.game.boss_health_bar() == Some(true) {
            self.boss_seen = Some(now);
        }
        self.dlc = self.game.owns_dlc().unwrap_or(true);
        for (dead, boss) in self.defeated.iter_mut().zip(&self.route.bosses) {
            *dead = self.game.flag(boss.flag).unwrap_or(false);
        }
        self.drop_map_messages();
        self.follow_player(now);
        self.retarget();
        self.place_beacon(now);
    }

    fn place_beacon(&self, now: Instant) {
        if !self.map.beacon {
            return;
        }
        let boss = self.target.map(|i| &self.route.bosses[i]);
        // Whoever is inside with the boss has found the way, and needs no light in the fight.
        let inside = boss.zip(self.game.player()).is_some_and(|(b, p)| !p.is_outdoors() && p.same_map(&b.position));
        self.game.show_beacon(boss.map(|b| b.way()), !inside && !self.in_boss_fight(now));
    }

    fn follow_player(&mut self, now: Instant) {
        // Where there is no region, such as in the Roundtable Hold, the last one stays.
        let stage = |place| self.route.stage_at(&place, self.game.region());
        let Some(here) = self.game.player().and_then(stage) else { return };
        if self.region == Some(here) {
            self.next_region = None;
            return;
        }
        let since = self.next_region.filter(|(r, _)| *r == here).map_or(now, |(_, since)| since);
        self.next_region = Some((here, since));
        if self.region.is_none() || now - since >= REGION_AFTER {
            self.region = Some(here);
            self.next_region = None;
            info!("region: {} ({:?})", self.route.stages[here].name, self.game.region());
        }
    }

    pub fn act(&mut self, action: Action, now: Instant) {
        match action {
            Action::ToggleHud => self.show_hud = !self.show_hud,
            Action::ToggleList => self.show_list = !self.show_list,
            Action::NextTarget => {
                let after = self.target.map_or(0, |t| t + 1);
                self.chosen = self.first_open(after).or_else(|| self.first_open(0));
                self.retarget();
            }
            Action::ResetTarget => {
                self.chosen = None;
                self.retarget();
            }
            Action::UnlockMap => self.unlock_map(now),
        }
    }

    /// Bosses in play: all of them, or only the base game without the DLC.
    pub fn in_play(&self, boss: usize) -> bool {
        self.dlc || !self.route.bosses[boss].dlc
    }

    pub fn is_open(&self, boss: usize) -> bool {
        self.in_play(boss) && !self.defeated[boss]
    }

    /// Defeated and total number of bosses among those that match.
    pub fn count(&self, matches: impl Fn(usize) -> bool) -> (usize, usize) {
        let all = (0..self.defeated.len()).filter(|&i| self.in_play(i) && matches(i));
        all.fold((0, 0), |(dead, total), i| (dead + self.defeated[i] as usize, total + 1))
    }

    fn first_open(&self, from: usize) -> Option<usize> {
        (from..self.defeated.len()).find(|&i| self.is_open(i))
    }

    fn retarget(&mut self) {
        self.chosen = self.chosen.filter(|&i| self.is_open(i));
        self.target = self.chosen.or_else(|| self.first_open(0));
        if self.map.marker && self.marked != Some(self.target) {
            let boss = self.target.map(|i| &self.route.bosses[i]);
            let marker = boss.map(|b| MarkerTarget {
                position: b.position,
                label: Label::Character(b.name_id),
                hide_flag: b.flag,
            });
            let entrance = boss.filter(|_| self.map.entrance_marker).and_then(|b| {
                let e = b.entrance?;
                Some(MarkerTarget { position: e.position, label: Label::Place(e.place_id), hide_flag: b.flag })
            });
            self.marker_works = self.game.show_markers(marker, entrance);
            self.marked = Some(self.target);
            info!("target: {:?}, marker ok: {}", self.target.map(|i| self.route.bosses[i].name), self.marker_works);
        }
    }

    fn unlock_map(&mut self, now: Instant) {
        if !self.in_world(now) {
            return self.say("Load a character first, then unlock the map.", now);
        }
        let dlc_flags = if self.dlc { DLC_MAP_FLAGS } else { &[] };
        let locked: Vec<u32> =
            [BASE_MAP_FLAGS, dlc_flags].concat().into_iter().filter(|&f| self.game.flag(f) != Some(true)).collect();
        if locked.is_empty() {
            return self.say("The whole map is already unlocked.", now);
        }
        // It goes into the save file for good, so one stray key press must not do it.
        if self.unlock_asked.take().is_none_or(|t| now - t > CONFIRM_WITHIN) {
            self.unlock_asked = Some(now);
            return self.say("Press again to unlock the whole map. This is saved and cannot be undone.", now);
        }
        let failed: Vec<u32> = locked.iter().copied().filter(|&f| !self.game.set_flag(f, true)).collect();
        self.unwanted_messages = locked.iter().filter(|&&f| f < 63000).map(|f| f + MAP_MESSAGE).collect();
        if failed.is_empty() {
            info!("unlocked {} map flags", locked.len());
            self.say("Whole map unlocked. Open the map to see it.", now);
        } else {
            warn!("could not set map flags {failed:?}");
            self.say("Part of the map could not be unlocked. See boss_route.log.", now);
        }
    }

    /// Without this the map asks to confirm "A new map has been found" about 20 times in a row.
    fn drop_map_messages(&mut self) {
        let before = self.unwanted_messages.len();
        let game = &self.game;
        self.unwanted_messages.retain(|&f| game.flag(f) != Some(true) || !game.set_flag(f, false));
        if self.unwanted_messages.len() < before {
            info!("dropped {} map messages", before - self.unwanted_messages.len());
        }
    }

    pub fn say(&mut self, text: &str, now: Instant) {
        self.message = Some((text.to_owned(), now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct World {
        stats: Stats,
        flags: HashSet<u32>,
        no_dlc: bool,
        boss_bar: bool,
        marker: Option<MarkerTarget>,
        entrance: Option<MarkerTarget>,
        player: Option<MapPosition>,
        marker_moves: usize,
        beacon: Option<(Option<MapPosition>, bool)>,
    }

    struct Fake(Arc<Mutex<World>>);

    impl GameLink for Fake {
        fn stats(&self) -> Option<Stats> {
            Some(self.0.lock().unwrap().stats)
        }
        fn flag(&self, id: u32) -> Option<bool> {
            Some(self.0.lock().unwrap().flags.contains(&id))
        }
        fn set_flag(&self, id: u32, on: bool) -> bool {
            let flags = &mut self.0.lock().unwrap().flags;
            if on {
                flags.insert(id)
            } else {
                flags.remove(&id)
            };
            true
        }
        fn owns_dlc(&self) -> Option<bool> {
            Some(!self.0.lock().unwrap().no_dlc)
        }
        fn boss_health_bar(&self) -> Option<bool> {
            Some(self.0.lock().unwrap().boss_bar)
        }
        fn player(&self) -> Option<MapPosition> {
            self.0.lock().unwrap().player
        }
        fn region(&self) -> Option<u32> {
            None
        }
        fn show_beacon(&self, place: Option<MapPosition>, may_place: bool) {
            self.0.lock().unwrap().beacon = Some((place, may_place));
        }
        fn show_markers(&mut self, boss: Option<MarkerTarget>, entrance: Option<MarkerTarget>) -> bool {
            let mut w = self.0.lock().unwrap();
            w.marker = boss;
            w.entrance = entrance;
            w.marker_moves += 1;
            true
        }
    }

    struct Session {
        app: App,
        world: Arc<Mutex<World>>,
        now: Instant,
    }

    impl Session {
        fn new() -> Self {
            let world = Arc::new(Mutex::new(World::default()));
            let app = App::new(Route::embedded(), Box::new(Fake(world.clone())), true, MapConfig::default());
            Self { app, world, now: Instant::now() }
        }
        /// Plays for two refreshes with the in-game time running.
        fn play(&mut self) {
            for _ in 0..2 {
                self.now += Duration::from_millis(300);
                self.world.lock().unwrap().stats.play_time_ms += 300;
                self.app.tick(self.now);
            }
        }
        fn kill(&mut self, flag: u32) {
            self.world.lock().unwrap().flags.insert(flag);
            self.play();
        }
        fn target(&self) -> u32 {
            self.app.route.bosses[self.app.target.unwrap()].flag
        }
        fn press(&mut self, a: Action) {
            self.app.act(a, self.now);
        }
    }

    #[test]
    fn marks_the_first_boss_left_and_moves_on_after_a_kill() {
        let mut s = Session::new();
        s.play();
        assert_eq!(s.target(), 18000850);
        assert_eq!(s.world.lock().unwrap().marker.unwrap().hide_flag, 18000850);
        s.kill(18000850);
        assert_eq!(s.target(), 31030800);
        assert_eq!(s.app.count(|_| true), (1, 207));
        s.play();
        assert_eq!(s.world.lock().unwrap().marker_moves, 2, "only written when it changes");
    }

    #[test]
    fn does_nothing_on_the_title_screen() {
        let mut s = Session::new();
        for _ in 0..5 {
            s.now += Duration::from_secs(1);
            s.app.tick(s.now);
        }
        assert!(!s.app.in_world(s.now));
        s.press(Action::UnlockMap);
        s.press(Action::UnlockMap);
        assert_eq!(s.app.target, None);
        assert!(s.world.lock().unwrap().flags.is_empty());
    }

    #[test]
    fn a_chosen_boss_stays_until_it_is_dead() {
        let mut s = Session::new();
        s.play();
        s.press(Action::NextTarget);
        s.press(Action::NextTarget);
        assert_eq!(s.target(), 31150800);
        s.play();
        assert_eq!(s.target(), 31150800);
        s.kill(31150800);
        assert_eq!(s.target(), 18000850, "back to the route");
        s.press(Action::NextTarget);
        s.press(Action::ResetTarget);
        assert_eq!(s.target(), 18000850);
    }

    #[test]
    fn a_chosen_boss_survives_loading_screens_but_not_another_character() {
        let mut s = Session::new();
        s.play();
        s.press(Action::NextTarget);
        s.now += Duration::from_secs(20);
        s.play();
        assert_eq!(s.target(), 31030800);
        s.world.lock().unwrap().stats.play_time_ms = 1;
        s.play();
        assert_eq!(s.target(), 18000850);
    }

    #[test]
    fn unlocking_the_map_needs_two_presses_in_time() {
        let mut s = Session::new();
        s.play();
        s.press(Action::UnlockMap);
        assert!(s.world.lock().unwrap().flags.is_empty());
        for _ in 0..12 {
            s.play();
        }
        s.press(Action::UnlockMap);
        assert!(s.world.lock().unwrap().flags.is_empty(), "the first press ran out");
        s.press(Action::UnlockMap);
        let flags = s.world.lock().unwrap().flags.clone();
        assert_eq!(flags.len(), 36);
        assert!([62010, 62064, 82001, 62084, 82002].iter().all(|f| flags.contains(f)));
        let boss = |f: &u32| s.app.route.bosses.iter().any(|b| b.flag == *f);
        assert!(!flags.iter().any(boss), "must not touch boss flags");
    }

    #[test]
    fn stays_hidden_while_a_character_loads() {
        let mut s = Session::new();
        s.now += REFRESH;
        s.app.tick(s.now);
        s.world.lock().unwrap().stats.play_time_ms = 22_822_418;
        s.now += REFRESH;
        s.app.tick(s.now);
        assert!(!s.app.in_world(s.now), "the clock jumped, it is not running yet");
        s.play();
        assert!(s.app.in_world(s.now));
    }

    #[test]
    fn an_unlocked_map_does_not_announce_every_piece() {
        let mut s = Session::new();
        // Found by hand before, with its message still waiting.
        s.world.lock().unwrap().flags.extend([62010, 63010]);
        s.play();
        s.press(Action::UnlockMap);
        s.press(Action::UnlockMap);
        s.play();
        // The game's scripts react later, and not all at once.
        for message in [63011, 63084] {
            s.world.lock().unwrap().flags.insert(message);
            s.play();
            assert!(!s.world.lock().unwrap().flags.contains(&message));
        }
        let flags = s.world.lock().unwrap().flags.clone();
        assert!([62010, 62011, 62084, 63010].iter().all(|f| flags.contains(f)));
    }

    #[test]
    fn a_boss_fight_lasts_through_a_phase_change() {
        let mut s = Session::new();
        s.play();
        assert!(!s.app.in_boss_fight(s.now));
        s.world.lock().unwrap().boss_bar = true;
        s.play();
        assert!(s.app.in_boss_fight(s.now));
        s.world.lock().unwrap().boss_bar = false;
        s.play();
        assert!(s.app.in_boss_fight(s.now), "between two phases");
        for _ in 0..8 {
            s.play();
        }
        assert!(!s.app.in_boss_fight(s.now));
    }

    #[test]
    fn without_the_dlc_its_bosses_and_map_are_left_out() {
        let mut s = Session::new();
        s.world.lock().unwrap().no_dlc = true;
        s.play();
        assert_eq!(s.app.count(|_| true), (0, 165));
        s.press(Action::UnlockMap);
        s.press(Action::UnlockMap);
        assert!(!s.world.lock().unwrap().flags.contains(&82002));
    }

    #[test]
    fn marks_the_entrance_only_for_bosses_indoors() {
        let mut s = Session::new();
        s.play();
        let entrance = |s: &Session| s.world.lock().unwrap().entrance;
        // The Soldier of Godrick is in the Cave of Knowledge.
        assert_eq!(entrance(&s).map(|e| (e.label, e.hide_flag)), Some((Label::Place(18000), 18000850)));
        while s.app.route.bosses[s.app.target.unwrap()].entrance.is_some() {
            s.press(Action::NextTarget);
        }
        assert_eq!(entrance(&s), None);
        assert!(s.world.lock().unwrap().marker.is_some());
    }

    #[test]
    fn the_region_follows_the_player_after_a_moment() {
        let mut s = Session::new();
        let at = |area, grid_x| Some(MapPosition { area, grid_x, grid_z: 0, xyz: [0.0; 3], layer_mask: 0 });
        let go = |s: &Session, place| s.world.lock().unwrap().player = place;
        let name = |s: &Session| s.app.region.map(|r| s.app.route.stages[r].name);
        s.play();
        assert_eq!(name(&s), None);
        go(&s, at(10, 0));
        s.play();
        assert_eq!(name(&s), Some("Stormhill and Stormveil"), "at once for the first one");
        go(&s, at(14, 0));
        s.play();
        assert_eq!(name(&s), Some("Stormhill and Stormveil"));
        (0..6).for_each(|_| s.play());
        assert_eq!(name(&s), Some("Raya Lucaria and north Liurnia"));
        go(&s, at(11, 10));
        (0..6).for_each(|_| s.play());
        assert_eq!(name(&s), Some("Raya Lucaria and north Liurnia"), "the Roundtable Hold is no region");
    }

    #[test]
    fn the_beacon_leaves_a_beaten_boss() {
        let mut s = Session::new();
        let beacon = |s: &Session| s.world.lock().unwrap().beacon.unwrap().0;
        s.play();
        let beaten = s.app.target.unwrap();
        s.kill(s.target());
        assert_ne!(s.app.target, Some(beaten));
        assert_eq!(beacon(&s), Some(s.app.route.bosses[s.app.target.unwrap()].way()));
        assert_ne!(beacon(&s), Some(s.app.route.bosses[beaten].way()));

        let all: Vec<u32> = s.app.route.bosses.iter().map(|b| b.flag).collect();
        s.world.lock().unwrap().flags.extend(all);
        s.play();
        assert_eq!(beacon(&s), None, "nothing left to beat");
    }

    #[test]
    fn the_beacon_shows_the_way_to_the_target() {
        let mut s = Session::new();
        let beacon = |s: &Session| s.world.lock().unwrap().beacon;
        assert_eq!(beacon(&s), None);
        s.play();
        let first = &s.app.route.bosses[s.app.target.unwrap()];
        assert_eq!(beacon(&s), Some((Some(first.way()), true)));

        let inside = (0..).find(|&i| s.app.route.bosses[i].entrance.is_some()).unwrap();
        s.app.chosen = Some(inside);
        s.play();
        let boss = &s.app.route.bosses[inside];
        let (entrance, room) = (boss.entrance.as_ref().unwrap().position, boss.position);
        assert_eq!(beacon(&s), Some((Some(entrance), true)));
        s.world.lock().unwrap().player = Some(room);
        s.play();
        assert_eq!(beacon(&s), Some((Some(entrance), false)), "in the dungeon");
        s.world.lock().unwrap().player = None;
        s.world.lock().unwrap().boss_bar = true;
        s.play();
        assert_eq!(beacon(&s), Some((Some(entrance), false)), "in a fight");

        let mut off = Session::new();
        off.app.map.beacon = false;
        off.play();
        assert_eq!(beacon(&off), None);
    }

    #[test]
    fn the_entrance_marker_can_be_turned_off() {
        let mut s = Session::new();
        s.app.map.entrance_marker = false;
        s.play();
        assert_eq!(s.world.lock().unwrap().entrance, None);
        assert!(s.world.lock().unwrap().marker.is_some());
    }

    #[test]
    fn removes_the_marker_when_everything_is_dead() {
        let mut s = Session::new();
        let all: Vec<u32> = s.app.route.bosses.iter().map(|b| b.flag).collect();
        s.world.lock().unwrap().flags.extend(all);
        s.play();
        assert_eq!(s.app.target, None);
        assert_eq!(s.world.lock().unwrap().marker, None);
        assert_eq!(s.world.lock().unwrap().entrance, None);
        s.press(Action::NextTarget);
        assert_eq!(s.app.target, None);
    }
}
