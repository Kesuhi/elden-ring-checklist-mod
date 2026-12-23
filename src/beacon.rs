//! The blue beacon at the next boss: the same one the player can place on the world map.
//!
//! The game goes through its beacons in its own update, so they are only changed from there. The
//! rest of the mod leaves a wish, and a hook on that update carries it out.

use crate::mem::{pointer, read, write};
use crate::route::MapPosition;
use crate::scan::rip_target;
use hudhook::mh::{MH_ApplyQueued, MH_STATUS, MhHook};
use std::sync::{Mutex, OnceLock};
use tracing::{info, warn};

/// The map's update, which runs every frame in the world.
pub const UPDATE: &str = "48 85 D2 0F 84 ?? ?? ?? ?? 55 53 56 57 48 8D 6C 24 F8 48 81 EC 08 01 00 00 \
                          48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 45 D0 48 8B 05";
/// Where the update loads the menu manager.
const MENU_MAN_IN_UPDATE: usize = 0x27;
pub const PLACE: &str = "48 89 5C 24 08 48 89 74 24 10 57 48 83 EC 20 48 8D 99 00 03 00 00 49 8B F8";
pub const REMOVE: &str = "48 89 5C 24 08 48 89 74 24 10 57 48 83 EC 20 48 8D 99 00 03 00 00 48 8B F2 48 8B 03";
/// Turns a position on a map into one on the world map. False if this converter is for another map.
pub const CONVERT: &str = "40 53 57 48 83 EC 68 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 44 24 50 41 8B 41 08 \
                           48 8B D9 48 8B 49 28";

type Update = unsafe extern "system" fn(view: usize, player: usize, camera: usize);
type Place = unsafe extern "system" fn(view: usize, map: u32, at: *const [f32; 2]) -> bool;
type Remove = unsafe extern "system" fn(view: usize, item: usize) -> bool;
type Convert = unsafe extern "system" fn(conv: usize, out: *mut [f32; 2], map: *const u32, at: *const [f32; 3]) -> bool;
type Count = unsafe extern "system" fn(list: usize) -> i32;
type Get = unsafe extern "system" fn(list: usize, index: i32) -> usize;

// Field offsets in the map view.
const PLAYER_AT: usize = 0x28;
const CONVERTERS: usize = 0xF8;
const CONVERTER_COUNT: usize = 0x280;
const LIST: usize = 0x300;
const REDRAW_LIGHTS: usize = 0x3C4;
/// In the menu manager: 0 unless the world map is open or loading.
const MAP_SCREEN: usize = 0xCD;

/// The game's own limit. One more makes it delete the oldest.
const MOST_BEACONS: usize = 5;
/// The game deletes a beacon the player walks into. It comes back once the player is this far away.
const COMES_BACK_AT: f32 = 20.0;
/// The update runs every frame, and this often is enough.
const EVERY: u32 = 15;

/// A place on the world map.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    /// 0 overworld, 1 underground, 10 Realm of Shadow.
    map: u8,
    at: [f32; 2],
}

impl Spot {
    fn is(&self, other: &Self) -> bool {
        self.map == other.map && self.distance(other.at) < 0.01
    }

    fn distance(&self, at: [f32; 2]) -> f32 {
        (self.at[0] - at[0]).hypot(self.at[1] - at[1])
    }
}

/// Where the beacon should be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wish {
    pub place: Option<MapPosition>,
    /// False leaves a missing beacon missing.
    pub may_place: bool,
}

/// `None` until a character is in the world.
static WISH: Mutex<Option<Wish>> = Mutex::new(None);
static BEACON: OnceLock<Beacon> = OnceLock::new();

pub fn wish(wish: Wish) {
    *WISH.lock().unwrap_or_else(|e| e.into_inner()) = Some(wish);
}

/// Addresses of the game's functions.
#[derive(Clone, Copy)]
pub struct Functions {
    pub update: usize,
    pub place: usize,
    pub remove: usize,
    pub convert: usize,
}

struct Beacon {
    original: Update,
    place: Place,
    remove: Remove,
    convert: Convert,
    menu_man: usize,
    /// Everywhere the mod puts beacons, which is how it tells its own from the player's.
    places: Vec<MapPosition>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    calls: u32,
    /// `places` on the world map.
    ours: Vec<Spot>,
    broken: bool,
}

/// Hooks the game. MinHook has to be running, which is the case once the overlay is.
pub fn install(functions: Functions, places: Vec<MapPosition>) -> Result<(), MH_STATUS> {
    let load = functions.update + MENU_MAN_IN_UPDATE;
    let Some(offset) = read(load + 3) else { return Err(MH_STATUS::MH_ERROR_NOT_EXECUTABLE) };
    // SAFETY: the signatures cover the argument handling of exactly these functions. The hook is
    // enabled only after everything it uses is in place.
    unsafe {
        let hook = MhHook::new(functions.update as *mut _, on_update as *mut _)?;
        let beacon = Beacon {
            original: std::mem::transmute::<*mut _, Update>(hook.trampoline()),
            place: std::mem::transmute::<usize, Place>(functions.place),
            remove: std::mem::transmute::<usize, Remove>(functions.remove),
            convert: std::mem::transmute::<usize, Convert>(functions.convert),
            menu_man: rip_target(load, 3, offset),
            places,
            state: Mutex::default(),
        };
        if BEACON.set(beacon).is_err() {
            return Err(MH_STATUS::MH_ERROR_ALREADY_CREATED);
        }
        hook.queue_enable()?;
        MH_ApplyQueued().ok_context("MH_ApplyQueued")
    }
}

unsafe extern "system" fn on_update(view: usize, player: usize, camera: usize) {
    let Some(beacon) = BEACON.get() else { return };
    // SAFETY: the game's own call, passed on as it came.
    unsafe { (beacon.original)(view, player, camera) };
    if view != 0 && player != 0 {
        beacon.after_update(view);
    }
}

impl Beacon {
    fn after_update(&self, view: usize) {
        // Never wait here: that would hold up the game.
        let Ok(mut state) = self.state.try_lock() else { return };
        state.calls = state.calls.wrapping_add(1);
        if state.broken || !state.calls.is_multiple_of(EVERY) {
            return;
        }
        let Some(wish) = WISH.try_lock().ok().and_then(|w| *w) else { return };
        // The map screen holds on to the beacon under the cursor, so nothing may vanish there.
        if pointer(self.menu_man).and_then(|m| read::<u8>(m + MAP_SCREEN)) != Some(0) {
            return;
        }
        if state.ours.is_empty() {
            state.ours = self.places.iter().filter_map(|p| self.spot(view, p)).collect();
            info!("beacon: {} of {} places are on the world map", state.ours.len(), self.places.len());
        }
        let wanted = wish.place.and_then(|p| self.spot(view, &p));
        let Some(here) = read::<[u32; 2]>(view + PLAYER_AT).map(|v| v.map(f32::from_bits)) else { return };
        let Some(items) = self.items(view) else { return };
        let active: Vec<Spot> = items.iter().map(|(_, spot)| *spot).collect();
        let plan = plan(&active, &state.ours, wanted, wish.may_place, here);

        for &i in &plan.remove {
            // SAFETY: the item is from the list as it is now, and this is the game's own thread.
            let gone = unsafe { (self.remove)(view, items[i].0) };
            info!("beacon: removed {:?}, ok: {gone}", active[i]);
        }
        if let Some(spot) = plan.place {
            // SAFETY: as above. The game copies the position.
            let placed = unsafe { (self.place)(view, spot.map.into(), &spot.at) };
            info!("beacon: placed {spot:?}, ok: {placed}");
            // Without this check, a beacon the mod does not recognise would be placed again and
            // again, until the player's own are gone.
            if !self.items(view).is_some_and(|items| items.iter().any(|(_, s)| s.is(&spot))) {
                warn!("beacon: it is not where it should be, so the beacon is off until the next start");
                state.broken = true;
            }
        }
        if plan.place.is_some() || !plan.remove.is_empty() {
            write(view + REDRAW_LIGHTS, &[1]);
        }
    }

    fn spot(&self, view: usize, place: &MapPosition) -> Option<Spot> {
        let map = u32::from_be_bytes([place.area, place.grid_x, place.grid_z, 0]);
        let converters = read::<usize>(view + CONVERTER_COUNT)?.min(3);
        (0..converters).find_map(|i| {
            let mut at = [0.0f32; 2];
            // SAFETY: a converter of the live view. The function reads the position and writes `at`.
            let fits = unsafe { (self.convert)(view + CONVERTERS + i * 0x30, &mut at, &map, &place.xyz) };
            let map = match i {
                0 if place.area == 12 => 1,
                0 => 0,
                1 => 1,
                _ => 10,
            };
            (fits && at.iter().all(|v| v.is_finite())).then_some(Spot { map, at })
        })
    }

    /// The beacons on the map, each with the game's object for it.
    fn items(&self, view: usize) -> Option<Vec<(usize, Spot)>> {
        let list = view + LIST;
        let functions = pointer(list)?;
        let (count, get) = (pointer(functions + 0x08)?, pointer(functions + 0x10)?);
        // SAFETY: the list's own functions, called the way the game's `REMOVE` calls them.
        let (count, get) =
            unsafe { (std::mem::transmute::<usize, Count>(count), std::mem::transmute::<usize, Get>(get)) };
        (0..unsafe { count(list) })
            .map(|i| {
                let item = unsafe { get(list, i) };
                let slot = pointer(item + 0x10)? + read::<u32>(item + 0x18)? as usize * 16;
                let [_, x, y, kind] = read::<[u32; 4]>(slot)?;
                Some((item, Spot { map: kind as u8, at: [f32::from_bits(x), f32::from_bits(y)] }))
            })
            .collect()
    }
}

#[derive(Debug, Default, PartialEq)]
struct Plan {
    remove: Vec<usize>,
    place: Option<Spot>,
}

/// What to change so that `wanted` is the only beacon of ours.
fn plan(active: &[Spot], ours: &[Spot], wanted: Option<Spot>, may_place: bool, player: [f32; 2]) -> Plan {
    let keep = wanted.and_then(|w| active.iter().position(|a| a.is(&w)));
    let is_ours = |spot: &Spot| ours.iter().any(|o| o.is(spot));
    let remove: Vec<usize> = (0..active.len()).filter(|&i| Some(i) != keep && is_ours(&active[i])).collect();
    let room = active.len() - remove.len() < MOST_BEACONS;
    let place = wanted.filter(|w| keep.is_none() && may_place && room && w.distance(player) > COMES_BACK_AT);
    Plan { remove, place }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: [f32; 2] = [9000.0, 9000.0];

    fn spot(x: f32) -> Spot {
        Spot { map: 0, at: [x, 50.0] }
    }

    #[test]
    fn moves_our_beacon_and_leaves_the_players_alone() {
        let ours = [spot(100.0), spot(200.0), spot(300.0)];
        let own = spot(150.0);
        let go = |active: &[Spot], wanted| plan(active, &ours, wanted, true, FAR);
        assert_eq!(go(&[own], Some(ours[0])), Plan { remove: vec![], place: Some(ours[0]) });
        assert_eq!(go(&[own, ours[0]], Some(ours[0])), Plan::default());
        assert_eq!(go(&[ours[0], own], Some(ours[1])), Plan { remove: vec![0], place: Some(ours[1]) });
        assert_eq!(go(&[ours[0], own, ours[2]], None), Plan { remove: vec![0, 2], place: None });
        assert_eq!(go(&[ours[0], ours[0]], Some(ours[0])), Plan { remove: vec![1], place: None });
        let underground = Spot { map: 1, ..ours[0] };
        assert_eq!(go(&[underground], None), Plan::default(), "same place on another map");
    }

    #[test]
    fn never_pushes_out_a_beacon_of_the_player() {
        let ours = [spot(100.0), spot(200.0)];
        let own: Vec<Spot> = (0..5).map(|i| spot(1000.0 + i as f32)).collect();
        assert_eq!(plan(&own, &ours, Some(ours[0]), true, FAR), Plan::default());
        // The slot our last beacon had is free again.
        let four = [&own[..4], &[ours[1]]].concat();
        assert_eq!(plan(&four, &ours, Some(ours[0]), true, FAR), Plan { remove: vec![4], place: Some(ours[0]) });
    }

    #[test]
    fn comes_back_only_when_the_player_has_left() {
        let ours = [spot(100.0)];
        let place = |may, x| plan(&[], &ours, Some(ours[0]), may, [x, 50.0]).place;
        assert_eq!(place(true, 101.0), None);
        assert_eq!(place(true, 119.0), None);
        assert_eq!(place(true, 121.0), Some(ours[0]));
        assert_eq!(place(false, 500.0), None);
        // It is not taken away from under the player either: the game does that.
        assert_eq!(plan(&ours, &ours, Some(ours[0]), false, ours[0].at), Plan::default());
    }
}
