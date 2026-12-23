//! Everything that knows how Elden Ring looks in memory.
//!
//! Each feature resolves on its own, so a game patch that breaks one leaves the others working.

use crate::app::{GameLink, Label, MarkerTarget, Stats};
use crate::beacon;
use crate::mem::{self, pointer, read};
use crate::route::{MapPosition, TILE};
use crate::scan::{Pattern, code_sections, rip_target};
use hudhook::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use hudhook::windows::core::PCWSTR;
use tracing::{info, warn};

// Static pointers: `mov reg, [rip+x]`, with the instruction at the given offset into the match.
const GAME_DATA_MAN: (&str, usize) = ("48 8B 05 ?? ?? ?? ?? 48 85 C0 74 05 48 8B 40 58 C3 C3", 0);
const EVENT_FLAG_MAN: (&str, usize) = ("48 8B 3D ?? ?? ?? ?? 48 85 FF ?? ?? 32 C0 E9", 0);
const PARAM_LIST: (&str, usize) = ("48 8B 0D ?? ?? ?? ?? 48 85 C9 0F 84 ?? ?? ?? ?? 45 33 C0 BA 90", 0);
const DLC_MAN: (&str, usize) = ("C6 80 F1 00 00 00 ?? 48 8B 0D ?? ?? ?? ?? 48 85 C9", 7);
/// The HUD. The match includes a field offset, so it also fails if the struct changes.
const HUD_MAN: (&str, usize) = ("48 8B 05 ?? ?? ?? ?? 48 85 C0 74 11 8B 80 3C 65 00 00 BF 01 00 00 00", 0);
/// The characters in the world. The match includes the offset of the player.
const WORLD_CHR_MAN: (&str, usize) = ("48 8B 05 ?? ?? ?? ?? 48 85 C0 0F 84 ?? ?? ?? ?? 48 8B 98 08 E5 01 00", 0);
/// The loaded part of the world. The match includes the offset of the region.
const FIELD_AREA: (&str, usize) = ("48 8B 05 ?? ?? ?? ?? 8B 88 E8 00 00 00 89 8B E8 06 00 00", 0);
// Functions: the match is the entry point.
const IS_EVENT_FLAG: &str = "48 83 EC 28 8B 12 85 D2";
const SET_EVENT_FLAG: &str = "48 89 5C 24 08 44 8B 49 1C 44 8B D2 33 D2 41 8B C2 41 F7 F1 41 8B D8 4C 8B D9";

type IsEventFlag = unsafe extern "system" fn(manager: usize, id: *const u32) -> bool;
type SetEventFlag = unsafe extern "system" fn(manager: usize, id: u32, state: bool);

pub struct Game {
    game_data_man: Option<usize>,
    event_flag_man: Option<usize>,
    param_list: Option<usize>,
    dlc_man: Option<usize>,
    hud_man: Option<usize>,
    world_chr_man: Option<usize>,
    field_area: Option<usize>,
    is_event_flag: Option<IsEventFlag>,
    set_event_flag: Option<SetEventFlag>,
    markers: Option<MarkerRows>,
    beacon: Option<beacon::Functions>,
}

impl Game {
    /// Finds everything in the running game's code.
    pub fn locate() -> Self {
        // SAFETY: a null name asks for the exe itself, which stays loaded.
        let base = unsafe { GetModuleHandleW(PCWSTR::null()) }.map_or(0, |m| m.0 as usize);
        let headers = read::<[u8; 4096]>(base).unwrap_or([0; 4096]);
        let sections: Vec<(usize, &[u8])> = code_sections(&headers)
            .into_iter()
            // SAFETY: the loader mapped these sections, and code is never unmapped.
            .map(|(va, len)| (base + va, unsafe { std::slice::from_raw_parts((base + va) as *const u8, len) }))
            .collect();

        let find = |name: &str, pattern: &str| {
            let hit = locate(&sections, pattern);
            match hit {
                Some(a) => info!("{name}: found at +{:X}", a - base),
                None => warn!("{name}: signature not found, features that need it are off"),
            }
            hit
        };
        let find_static = |name: &str, (pattern, at): (&str, usize)| {
            let instruction = find(name, pattern)? + at;
            Some(rip_target(instruction, 3, read(instruction + 3)?))
        };
        Self {
            game_data_man: find_static("GameDataMan", GAME_DATA_MAN),
            event_flag_man: find_static("EventFlagMan", EVENT_FLAG_MAN),
            param_list: find_static("ParamList", PARAM_LIST),
            dlc_man: find_static("DlcMan", DLC_MAN),
            hud_man: find_static("HudMan", HUD_MAN),
            world_chr_man: find_static("WorldChrMan", WORLD_CHR_MAN),
            field_area: find_static("FieldArea", FIELD_AREA),
            // SAFETY: the signatures cover the argument handling of exactly these two functions.
            is_event_flag: find("IsEventFlag", IS_EVENT_FLAG)
                .map(|a| unsafe { std::mem::transmute::<usize, IsEventFlag>(a) }),
            set_event_flag: find("SetEventFlag", SET_EVENT_FLAG)
                .map(|a| unsafe { std::mem::transmute::<usize, SetEventFlag>(a) }),
            markers: None,
            beacon: find("map update", beacon::UPDATE)
                .zip(find("place beacon", beacon::PLACE))
                .zip(find("remove beacon", beacon::REMOVE).zip(find("to world map", beacon::CONVERT)))
                .map(|((update, place), (remove, convert))| beacon::Functions { update, place, remove, convert }),
        }
    }

    /// The game's functions for beacons, if all of them were found.
    pub fn beacon(&self) -> Option<beacon::Functions> {
        self.beacon
    }

    /// True once the game has loaded its params, which is when its renderer is up too.
    pub fn is_ready(&self) -> bool {
        match self.param_list {
            Some(_) => self.map_points().is_some(),
            None => self.game_data_man.and_then(pointer).is_some(),
        }
    }

    fn map_points(&self) -> Option<ParamTable> {
        ParamTable::find(pointer(self.param_list?)?, "WorldMapPointParam")
    }

    fn flag_manager(&self) -> Option<usize> {
        pointer(self.event_flag_man?)
    }
}

impl GameLink for Game {
    fn stats(&self) -> Option<Stats> {
        let data = pointer(self.game_data_man?)?;
        Some(Stats { deaths: read(data + 0x94)?, play_time_ms: read(data + 0xA0)? })
    }

    fn flag(&self, id: u32) -> Option<bool> {
        let (manager, is_set) = (self.flag_manager()?, self.is_event_flag?);
        // SAFETY: `manager` is the live flag manager, and the function only reads.
        Some(unsafe { is_set(manager, &id) })
    }

    fn set_flag(&self, id: u32, on: bool) -> bool {
        let (Some(manager), Some(set)) = (self.flag_manager(), self.set_event_flag) else {
            return false;
        };
        // SAFETY: `manager` is the live flag manager. This is the call the game's scripts make.
        unsafe { set(manager, id, on) };
        self.flag(id) == Some(on)
    }

    fn owns_dlc(&self) -> Option<bool> {
        let dlc = pointer(self.dlc_man?)?;
        Some(read::<u8>(dlc + 0x11)? == 1)
    }

    fn boss_health_bar(&self) -> Option<bool> {
        // Three slots of 32 bytes, each with the handle of the boss it shows, or -1.
        let hud = pointer(self.hud_man?)?;
        let mut bosses = (0..3).map(|i| read::<u32>(hud + 0x5BF8 + i * 0x20));
        Some(bosses.any(|handle| handle.is_some_and(|h| h != u32::MAX)))
    }

    fn player(&self) -> Option<MapPosition> {
        // There is no player at the title screen.
        let player = pointer(pointer(self.world_chr_man?)? + 0x1E508)?;
        // Read in one go, so that the position and the map belong together.
        let [x, y, z, _facing, map] = read::<[u32; 5]>(player + 0x6C0)?;
        map_position(map, [x, y, z].map(f32::from_bits))
    }

    fn region(&self) -> Option<u32> {
        read(pointer(self.field_area?)? + 0xE8)
    }

    fn show_beacon(&self, place: Option<MapPosition>, may_place: bool) {
        beacon::wish(beacon::Wish { place, may_place });
    }

    fn show_markers(&mut self, boss: Option<MarkerTarget>, entrance: Option<MarkerTarget>) -> bool {
        let Some(table) = self.map_points() else { return false };
        // Another mod may have swapped the table since the last call.
        if self.markers.as_ref().is_none_or(|m| m.table != table.address) {
            self.markers = MarkerRows::borrow_from(&table);
            match &self.markers {
                Some(m) => {
                    info!("map markers use map point rows {:?}", m.rows.iter().map(|r| r.id).collect::<Vec<_>>())
                }
                None => warn!("no two unused map point rows found, the map markers are off"),
            }
        }
        let Some(markers) = &self.markers else { return false };
        let wanted = [(boss, BOSS_ICON), (entrance, ENTRANCE_ICON)];
        // Both are always written, so a failure on one does not leave the other behind.
        let written = markers.rows.iter().zip(wanted).filter(|(row, (target, icon))| match target {
            Some(t) => mem::write(row.address, &marker_bytes(&markers.template, t, *icon)),
            None => mem::write(row.address, &row.original),
        });
        written.count() == markers.rows.len()
    }
}

/// Turns the game's map id (area, column, row and size, one byte each) and a position on that map
/// into the form the route uses.
fn map_position(map: u32, mut xyz: [f32; 3]) -> Option<MapPosition> {
    // A character that was just created has no map yet.
    if map == u32::MAX || !xyz.iter().all(|v| v.is_finite()) {
        return None;
    }
    let [area, mut grid_x, mut grid_z, size] = map.to_be_bytes();
    // The open world also has maps of 2 x 2 and 4 x 4 tiles. The upper half of the byte is a variant.
    let size = size & 0xF;
    if matches!(area, 60 | 61) && size > 0 {
        if size > 2 {
            return None;
        }
        let tiles = f32::from(1u8 << size);
        for (grid, v) in [(&mut grid_x, 0), (&mut grid_z, 2)] {
            let at = f32::from(*grid) * tiles * TILE + (tiles - 1.0) * TILE / 2.0 + xyz[v];
            let tile = (at / TILE).round();
            *grid = tile as u8;
            xyz[v] = at - tile * TILE;
        }
    }
    Some(MapPosition { area, grid_x, grid_z, xyz, layer_mask: 0 })
}

fn locate(sections: &[(usize, &[u8])], pattern: &str) -> Option<usize> {
    let pattern = Pattern::new(pattern);
    let mut hits = sections.iter().filter_map(|(start, code)| Some(start + pattern.find_unique(code)?));
    let hit = hits.next()?;
    hits.next().is_none().then_some(hit)
}

/// One of the game's loaded parameter tables.
struct ParamTable {
    address: usize,
    /// Row id and row address.
    rows: Vec<(u32, usize)>,
}

impl ParamTable {
    fn find(list: usize, name: &str) -> Option<Self> {
        const ENTRIES: usize = 186;
        let wanted: Vec<u16> = name.encode_utf16().collect();
        (0..ENTRIES)
            .filter_map(|i| pointer(list + 0x88 + i * 0x48))
            .find(|&resource| wide_string_is(resource + 0x18, &wanted))
            .and_then(|resource| Self::read(pointer(pointer(resource + 0x80)? + 0x80)?))
    }

    fn read(address: usize) -> Option<Self> {
        let count = read::<u16>(address + 0x0A)? as usize;
        let rows = (0..count)
            .map(|i| {
                let info = address + 0x40 + i * 24;
                Some((read::<u32>(info)?, address + read::<usize>(info + 8)?))
            })
            .collect::<Option<_>>()?;
        Some(Self { address, rows })
    }
}

/// Compares the game's string type: up to 7 characters inline, longer ones behind a pointer.
fn wide_string_is(string: usize, wanted: &[u16]) -> bool {
    let equal = || {
        if read::<usize>(string + 0x10)? != wanted.len() {
            return None;
        }
        let text = if read::<usize>(string + 0x18)? > 7 { pointer(string)? } else { string };
        wanted.iter().enumerate().all(|(i, c)| read::<u16>(text + i * 2) == Some(*c)).then_some(())
    };
    equal().is_some()
}

const ROW_SIZE: usize = 256;
type Row = [u8; ROW_SIZE];

// Field offsets in WorldMapPointParam.
const EVENT_FLAG: usize = 0x04;
const ICON: usize = 0x0C;
const CLEARED_FLAG: usize = 0x14;
const LAYER_MASK: usize = 0x18;
const AREA: usize = 0x20;
const POSITION: usize = 0x24;
const TEXT_SLOTS: usize = 0x30;
const TEXT_TYPES: usize = 0x90;

/// The round red pin of quest targets. The game draws it for every pin with a character's name,
/// whatever icon the row asks for.
const BOSS_ICON: u16 = 87;
/// The doorway of the mining tunnels.
const ENTRANCE_ICON: u16 = 14;
/// A flag that is always on. Vanilla rows use it for "no condition".
const ALWAYS_ON: u32 = 6001;
const TEXT_TYPE_PLACE: u8 = 0;
const TEXT_TYPE_CHARACTER: u8 = 1;

/// Vanilla map points that the game never draws, borrowed for our markers.
struct MarkerRows {
    table: usize,
    rows: [BorrowedRow; 2],
    /// A vanilla quest target, so fields we do not understand keep values the game accepts.
    template: Row,
}

struct BorrowedRow {
    id: u32,
    address: usize,
    original: Row,
}

impl MarkerRows {
    fn borrow_from(table: &ParamTable) -> Option<Self> {
        // A different row size means the layout changed and our offsets are wrong.
        let [(_, first), (_, second), ..] = table.rows[..] else { return None };
        if second.wrapping_sub(first) != ROW_SIZE {
            return None;
        }
        let rows: Vec<BorrowedRow> = table
            .rows
            .iter()
            .filter_map(|&(id, address)| Some(BorrowedRow { id, address, original: read(address)? }))
            .collect();
        let icon = |r: &BorrowedRow| u16::from_le_bytes([r.original[ICON], r.original[ICON + 1]]);
        let template = rows.iter().find(|r| icon(r) == BOSS_ICON)?.original;
        // No icon and on no map layer: the game skips these rows.
        let mut unused = rows.into_iter().filter(|r| icon(r) == 0 && r.original[LAYER_MASK] == 0);
        Some(Self { table: table.address, rows: [unused.next()?, unused.next()?], template })
    }
}

fn marker_bytes(template: &Row, target: &MarkerTarget, icon: u16) -> Row {
    let mut row = *template;
    let mut put = |at: usize, bytes: &[u8]| row[at..at + bytes.len()].copy_from_slice(bytes);
    let p = &target.position;

    put(EVENT_FLAG, &ALWAYS_ON.to_le_bytes());
    put(ICON, &icon.to_le_bytes());
    put(CLEARED_FLAG, &0u32.to_le_bytes());
    put(LAYER_MASK, &[p.layer_mask]);
    put(AREA, &[p.area, p.grid_x, p.grid_z]);
    for (i, v) in p.xyz.iter().enumerate() {
        put(POSITION + i * 4, &v.to_le_bytes());
    }
    // Eight text slots of (text id, show flag, hide flag). The pin is visible while one slot is.
    for slot in 0..8 {
        put(TEXT_SLOTS + slot * 12, &(-1i32).to_le_bytes());
        put(TEXT_SLOTS + slot * 12 + 4, &[0; 8]);
    }
    let (text_type, text_id) = match target.label {
        Label::Character(id) => (TEXT_TYPE_CHARACTER, id),
        Label::Place(id) => (TEXT_TYPE_PLACE, id),
    };
    put(TEXT_SLOTS, &text_id.to_le_bytes());
    put(TEXT_SLOTS + 8, &target.hide_flag.to_le_bytes());
    put(TEXT_TYPES, &[text_type, 0, 0, 0, 0, 0, 0, 0]);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> MarkerTarget {
        MarkerTarget {
            position: MapPosition { area: 60, grid_x: 42, grid_z: 36, xyz: [-11.5, 89.0, 47.25], layer_mask: 1 },
            label: Label::Character(904750000),
            hide_flag: 1042360800,
        }
    }

    #[test]
    fn marker_overrides_only_known_fields() {
        let row = marker_bytes(&[0xAB; ROW_SIZE], &target(), BOSS_ICON);
        let u32_at = |o: usize| u32::from_le_bytes(row[o..o + 4].try_into().unwrap());
        assert_eq!(u32_at(EVENT_FLAG), 6001);
        assert_eq!(row[LAYER_MASK], 1);
        assert_eq!(row[AREA..AREA + 3], [60, 42, 36]);
        assert_eq!(f32::from_bits(u32_at(POSITION + 8)), 47.25);
        assert_eq!(u32_at(0x30), 904750000);
        assert_eq!(u32_at(0x38), 1042360800);
        assert_eq!(u32_at(0x3C) as i32, -1);
        assert_eq!(row[TEXT_TYPES], TEXT_TYPE_CHARACTER);
        assert_eq!(row[0xB4], 0xAB, "zoom limits stay as in the template");
        let place = MarkerTarget { label: Label::Place(31150), ..target() };
        assert_eq!(marker_bytes(&[0xAB; ROW_SIZE], &place, ENTRANCE_ICON)[TEXT_TYPES], TEXT_TYPE_PLACE);
    }

    #[test]
    fn reads_map_ids_of_every_size() {
        let at = |map, x, z| map_position(map, [x, 5.0, z]).map(|p| (p.area, p.grid_x, p.grid_z, p.xyz));
        assert_eq!(at(0x3C2A2400, -11.5, 47.0), Some((60, 42, 36, [-11.5, 5.0, 47.0])));
        assert_eq!(at(0x3C2D3410, 1.0, 2.0), Some((60, 45, 52, [1.0, 5.0, 2.0])), "a variant of a map");
        // Tile 21, 18 of double size covers 42 to 43 and 36 to 37, with its origin in the middle.
        assert_eq!(at(0x3C151201, -128.0, 128.0), Some((60, 42, 37, [0.0, 5.0, 0.0])));
        // Tile 10, 9 of size four covers 40 to 43 and 36 to 39.
        assert_eq!(at(0x3C0A0902, 100.0, -384.0), Some((60, 42, 36, [-28.0, 5.0, 0.0])));
        assert_eq!(at(0x0C050000, 300.0, 1.0), Some((12, 5, 0, [300.0, 5.0, 1.0])), "indoors as it is");
        assert_eq!(at(u32::MAX, 0.0, 0.0), None);
        assert_eq!(at(0x3C2A2400, f32::NAN, 0.0), None);
    }

    /// A param resource laid out as the game has it, so the pointer walk is tested for real.
    #[test]
    fn borrows_unused_rows_and_gives_them_back() {
        let mut rows = vec![[0u8; ROW_SIZE]; 4];
        rows[0][ICON] = 5;
        rows[0][LAYER_MASK] = 1;
        rows[1][0x40] = 0x77; // no icon, no layer: unused
        rows[2][ICON] = BOSS_ICON as u8;
        rows[2][LAYER_MASK] = 1;
        rows[2][0xB5] = 1;
        rows[3][0x40] = 0x78; // also unused

        let data_at = 0x40 + 4 * 24;
        let mut table = vec![0u8; data_at + 4 * ROW_SIZE];
        table[0x0A] = 4;
        for (i, row) in rows.iter().enumerate() {
            let at = data_at + i * ROW_SIZE;
            table[0x40 + i * 24..][..8].copy_from_slice(&(100 + i as u64).to_le_bytes());
            table[0x40 + i * 24 + 8..][..8].copy_from_slice(&(at as u64).to_le_bytes());
            table[at..at + ROW_SIZE].copy_from_slice(row);
        }
        let name: Vec<u16> = "WorldMapPointParam".encode_utf16().collect();
        let mut header = [0usize; 0x11];
        header[0x10] = table.as_ptr() as usize;
        let mut resource = [0usize; 0x11];
        resource[0x18 / 8] = name.as_ptr() as usize;
        resource[0x28 / 8] = name.len();
        resource[0x30 / 8] = 23;
        resource[0x10] = header.as_ptr() as usize;
        let mut list = vec![0usize; 0x11 + 186 * 9];
        list[0x11 + 5 * 9] = resource.as_ptr() as usize;
        let list_static = Box::new(list.as_ptr() as usize);

        let mut game = Game {
            game_data_man: None,
            event_flag_man: None,
            param_list: Some(&*list_static as *const usize as usize),
            dlc_man: None,
            hud_man: None,
            world_chr_man: None,
            field_area: None,
            is_event_flag: None,
            set_event_flag: None,
            markers: None,
            beacon: None,
        };
        assert!(game.is_ready());
        let row = |i: usize| read::<Row>(table.as_ptr() as usize + data_at + i * ROW_SIZE).unwrap();
        assert!(game.show_markers(Some(target()), Some(target())));
        assert_eq!((row(1)[ICON], row(3)[ICON]), (BOSS_ICON as u8, ENTRANCE_ICON as u8));
        assert_eq!(row(1)[0xB5], 1, "taken from the quest template");
        assert!(game.show_markers(Some(target()), None));
        assert_eq!((row(1)[ICON], row(3)), (BOSS_ICON as u8, rows[3]));
        assert!(game.show_markers(None, None));
        assert_eq!((row(0), row(1), row(2), row(3)), (rows[0], rows[1], rows[2], rows[3]));
    }

    /// Checks the signatures against the installed game. Skipped where the game is not installed.
    #[test]
    fn signatures_match_the_installed_game() {
        let exe = std::env::var("ELDENRING_EXE")
            .unwrap_or_else(|_| r"C:\Program Files (x86)\Steam\steamapps\common\ELDEN RING\Game\eldenring.exe".into());
        let Ok(file) = std::fs::read(&exe) else {
            eprintln!("skipped, no game at {exe}");
            return;
        };
        let u32_at = |o: usize| u32::from_le_bytes(file[o..o + 4].try_into().unwrap()) as usize;
        let pe = u32_at(0x3C);
        let table = pe + 24 + u16::from_le_bytes([file[pe + 20], file[pe + 21]]) as usize;
        let sections: Vec<(usize, &[u8])> = code_sections(&file)
            .iter()
            .map(|&(va, _)| {
                let s = (0..).map(|i| table + i * 40).find(|&s| u32_at(s + 12) == va).unwrap();
                (va, &file[u32_at(s + 20)..][..u32_at(s + 16)])
            })
            .collect();
        for pattern in [
            GAME_DATA_MAN.0,
            EVENT_FLAG_MAN.0,
            PARAM_LIST.0,
            DLC_MAN.0,
            HUD_MAN.0,
            WORLD_CHR_MAN.0,
            FIELD_AREA.0,
            IS_EVENT_FLAG,
            SET_EVENT_FLAG,
            beacon::UPDATE,
            beacon::PLACE,
            beacon::REMOVE,
            beacon::CONVERT,
        ] {
            assert!(locate(&sections, pattern).is_some(), "{pattern}");
        }
    }
}
