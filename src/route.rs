//! The boss route: stages, bosses and checkpoints, parsed from the embedded data files.

use std::collections::HashMap;

const ROUTE: &str = include_str!("../data/route.txt");
const POSITIONS: &str = include_str!("../data/positions.csv");
const ENTRANCES: &str = include_str!("../data/entrances.csv");

/// The size of one tile of the open world in meters.
pub const TILE: f32 = 256.0;

/// Where a boss is, in the form the game's own map point rows use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapPosition {
    pub area: u8,
    pub grid_x: u8,
    pub grid_z: u8,
    pub xyz: [f32; 3],
    /// 1 overworld, 2 underground, 4 Realm of Shadow.
    pub layer_mask: u8,
}

impl MapPosition {
    pub fn is_outdoors(&self) -> bool {
        matches!(self.area, 60 | 61)
    }

    pub fn same_map(&self, other: &Self) -> bool {
        (self.area, self.grid_x, self.grid_z) == (other.area, other.grid_x, other.grid_z)
    }

    /// The horizontal distance in meters. `None` between maps that do not share coordinates.
    fn distance(&self, other: &Self) -> Option<f32> {
        if self.is_outdoors() && self.area == other.area {
            let along = |a: u8, x: f32, b: u8, y: f32| (a as f32 - b as f32) * TILE + x - y;
            let x = along(self.grid_x, self.xyz[0], other.grid_x, other.xyz[0]);
            let z = along(self.grid_z, self.xyz[2], other.grid_z, other.xyz[2]);
            return Some(x.hypot(z));
        }
        self.same_map(other).then(|| (self.xyz[0] - other.xyz[0]).hypot(self.xyz[2] - other.xyz[2]))
    }
}

/// The stages with bosses in one of the game's regions of the open world. Empty if not known.
fn stages_in(game_region: u32) -> &'static [&'static str] {
    match game_region / 1000 {
        6100 => &["Limgrave"],
        6101 => &["Stormhill and Stormveil"],
        6102 => &["Weeping Peninsula"],
        6200 | 6201 => &["Liurnia: lake and south", "Raya Lucaria and north Liurnia"],
        6202 => &["Radahn and Ranni’s road"],
        6300 => &["Altus Plateau"],
        6301 => &["Capital outskirts"],
        6302 => &["Mt. Gelmir and Volcano Manor"],
        6400 | 6401 => &["Caelid before the festival", "Radahn and Ranni’s road"],
        6402 => &["Dragonbarrow"],
        6500..=6502 => &["Mountaintops of the Giants"],
        6503 => &["Consecrated Snowfield and Mohgwyn"],
        6800 | 6810 => &["DLC: Gravesite Plain"],
        6820 | 6900 | 6902 => &["DLC: Castle Ensis and Scadu Altus"],
        6830 | 6840 => &["DLC: Cerulean Coast"],
        6841 | 6850 => &["DLC: Jagged Peak"],
        6860 => &["DLC: Abyssal Woods"],
        6901 | 6940 | 6941 => &["DLC: Ruins of Rauh"],
        6930 => &["DLC: Hinterland and Count Ymir"],
        _ => &[],
    }
}

#[derive(Debug)]
pub struct Boss {
    /// Event flag the game sets when the boss is defeated.
    pub flag: u32,
    pub name: &'static str,
    pub place: &'static str,
    pub note: &'static str,
    pub night_only: bool,
    pub can_be_lost: bool,
    pub quest: bool,
    pub major: bool,
    pub dlc: bool,
    pub stage: usize,
    pub position: MapPosition,
    /// The game's own text id for the boss name, 0 if unknown.
    pub name_id: i32,
    /// Where to go in, for bosses inside a cave, dungeon or castle.
    pub entrance: Option<Entrance>,
}

#[derive(Clone, Copy, Debug)]
pub struct Entrance {
    pub position: MapPosition,
    /// The game's own text id for the place name.
    pub place_id: i32,
}

impl Boss {
    pub fn has_tags(&self) -> bool {
        self.night_only || self.can_be_lost || self.quest
    }
}

#[derive(Debug)]
pub struct Stage {
    pub name: &'static str,
    pub color: [f32; 4],
    pub tip: &'static str,
}

/// A point in the route where moving on can cost you a boss.
#[derive(Debug)]
pub struct Checkpoint {
    /// Shown before this stage.
    pub before_stage: usize,
    pub title: &'static str,
    pub text: &'static str,
    /// Indexes of the bosses that should be dead by then.
    pub needs: Vec<usize>,
}

#[derive(Debug)]
pub struct Route {
    pub stages: Vec<Stage>,
    pub bosses: Vec<Boss>,
    pub checkpoints: Vec<Checkpoint>,
}

impl Boss {
    /// Where to go for this boss: the way in, or the boss itself in the open.
    pub fn way(&self) -> MapPosition {
        self.entrance.as_ref().map_or(self.position, |e| e.position)
    }
}

impl Route {
    pub fn embedded() -> Self {
        Self::parse(ROUTE, POSITIONS, ENTRANCES).expect("the embedded route is covered by tests")
    }

    /// The region this place is in: the stage of the nearest boss. In the open world, only stages in
    /// the game's own region count, because the nearest boss can be across a bay or up a cliff.
    /// `None` where no boss is on the same map, such as in the Roundtable Hold.
    pub fn stage_at(&self, place: &MapPosition, game_region: Option<u32>) -> Option<usize> {
        let stages = game_region.filter(|_| place.is_outdoors()).map_or(&[][..], stages_in);
        let nearest = |anywhere: bool| {
            let counts = |b: &&Boss| anywhere || stages.contains(&self.stages[b.stage].name);
            let near = self.bosses.iter().filter(counts).filter_map(|b| Some((b.position.distance(place)?, b.stage)));
            near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, stage)| stage)
        };
        nearest(false).or_else(|| nearest(true))
    }

    fn parse(route: &'static str, positions: &str, entrances: &str) -> Result<Self, String> {
        let positions = parse_positions(positions)?;
        let entrances = parse_positions(entrances)?;
        let mut stages: Vec<Stage> = Vec::new();
        let mut bosses: Vec<Boss> = Vec::new();
        let mut checkpoints = Vec::new();

        for line in route.lines().map(str::trim) {
            let err = |why: &str| format!("{why}: {line}");
            let field = |i: usize, s: &'static str| s.split('|').nth(i).unwrap_or("").trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            } else if let Some(rest) = line.strip_prefix('@') {
                let color = u32::from_str_radix(field(1, rest), 16).map_err(|_| err("bad color"))?;
                let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
                stages.push(Stage {
                    name: field(0, rest),
                    color: [channel(16), channel(8), channel(0), 1.0],
                    tip: field(2, rest),
                });
            } else if let Some(rest) = line.strip_prefix('!') {
                let needs = match field(2, rest) {
                    "all" => (0..bosses.len()).collect(),
                    flags => flags
                        .split(',')
                        .map(|f| bosses.iter().position(|b| b.flag.to_string() == f))
                        .collect::<Option<_>>()
                        .ok_or_else(|| err("checkpoint names an unknown boss"))?,
                };
                checkpoints.push(Checkpoint {
                    before_stage: stages.len(),
                    title: field(0, rest),
                    text: field(1, rest),
                    needs,
                });
            } else {
                let flag = field(0, line).parse().map_err(|_| err("bad flag"))?;
                let &(position, name_id) = positions.get(&flag).ok_or_else(|| err("no position"))?;
                let stage = stages.len().checked_sub(1).ok_or_else(|| err("boss before a stage"))?;
                let tags = field(3, line);
                bosses.push(Boss {
                    flag,
                    name: field(1, line),
                    place: field(2, line),
                    note: field(4, line),
                    night_only: tags.contains('N'),
                    can_be_lost: tags.contains('L'),
                    quest: tags.contains('T'),
                    major: tags.contains('M'),
                    dlc: stages[stage].name.starts_with("DLC"),
                    stage,
                    position,
                    name_id,
                    entrance: entrances.get(&flag).map(|&(position, place_id)| Entrance { position, place_id }),
                });
            }
        }
        Ok(Self { stages, bosses, checkpoints })
    }
}

/// Lines of `flag,area,grid_x,grid_z,x,y,z,layer_mask,text_id`.
fn parse_positions(csv: &str) -> Result<HashMap<u32, (MapPosition, i32)>, String> {
    csv.lines()
        .skip(1)
        .map(|line| {
            let parse = || {
                let f: Vec<&str> = line.trim().split(',').collect();
                let [flag, area, gx, gz, x, y, z, mask, name_id] = f[..] else { return None };
                let position = MapPosition {
                    area: area.parse().ok()?,
                    grid_x: gx.parse().ok()?,
                    grid_z: gz.parse().ok()?,
                    xyz: [x.parse().ok()?, y.parse().ok()?, z.parse().ok()?],
                    layer_mask: mask.parse().ok()?,
                };
                Some((flag.parse().ok()?, (position, name_id.parse().ok()?)))
            };
            parse().ok_or_else(|| format!("bad position: {line}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn holds_all_207_bosses_once() {
        let r = Route::embedded();
        assert_eq!(r.bosses.len(), 207);
        assert_eq!(r.bosses.iter().filter(|b| b.dlc).count(), 42);
        assert_eq!(r.bosses.iter().map(|b| b.flag).collect::<HashSet<_>>().len(), 207);
        assert!(r.bosses.iter().all(|b| !b.name.is_empty() && !b.place.is_empty()));
    }

    #[test]
    fn layers_fit_the_area() {
        for b in &Route::embedded().bosses {
            let expected = match b.position.area {
                12 => 2,
                20..=29 | 40..=43 | 61 => 4,
                _ => 1,
            };
            assert_eq!(b.position.layer_mask, expected, "{} {:?}", b.name, b.position);
            assert_eq!(b.dlc, expected == 4, "{}", b.name);
        }
    }

    #[test]
    fn everything_indoors_has_an_entrance_on_the_same_layer() {
        for b in &Route::embedded().bosses {
            // Jori fights in the open, but the only way there is through the Darklight Catacombs.
            let indoors = !b.position.is_outdoors() || b.flag == 2052430800;
            assert_eq!(b.entrance.is_some(), indoors, "{}", b.name);
            if let Some(e) = b.entrance {
                // The Chapel of Anticipation is only reached from the Four Belfries.
                assert_eq!(e.position.layer_mask, b.position.layer_mask, "{}", b.name);
                assert!(e.place_id > 0 && e.position != b.position, "{}", b.name);
            }
        }
    }

    #[test]
    fn finds_the_region_of_a_place() {
        let route = Route::embedded();
        let region = |area, grid_x, grid_z, x, z| {
            let place = MapPosition { area, grid_x, grid_z, xyz: [x, 0.0, z], layer_mask: 0 };
            route.stage_at(&place, None).map(|s| route.stages[s].name)
        };
        // Next to the Tree Sentinel, also when seen from the tile beside it.
        let sentinel = route.bosses.iter().find(|b| b.name == "Tree Sentinel").unwrap().position;
        let [x, _, z] = sentinel.xyz;
        assert_eq!(region(60, sentinel.grid_x, sentinel.grid_z, x + 5.0, z), Some("Limgrave"));
        assert_eq!(region(60, sentinel.grid_x + 1, sentinel.grid_z, x - 256.0, z), Some("Limgrave"));
        assert_eq!(region(10, 0, 0, 0.0, 0.0), Some("Stormhill and Stormveil"));
        assert_eq!(region(12, 5, 0, 0.0, 0.0), Some("Consecrated Snowfield and Mohgwyn"));
        assert_eq!(region(11, 10, 0, 0.0, 0.0), None, "Roundtable Hold");
        for b in &route.bosses {
            assert_eq!(b.position.distance(&b.position), Some(0.0));
        }
    }

    #[test]
    fn the_games_region_decides_between_stages() {
        let route = Route::embedded();
        // The Church of Dragon Communion: in Limgrave, but closer to a boss across the water.
        let church = MapPosition { area: 60, grid_x: 41, grid_z: 35, xyz: [0.0; 3], layer_mask: 0 };
        let name = |region| route.stage_at(&church, region).map(|s| route.stages[s].name);
        assert_eq!(name(Some(6100001)), Some("Limgrave"));
        assert_eq!(name(Some(6102001)), Some("Weeping Peninsula"));
        assert_eq!(name(Some(6903000)), name(None), "an id without a name");
        let inside = MapPosition { area: 10, grid_x: 0, grid_z: 0, ..church };
        let stage = route.stage_at(&inside, Some(6100001)).unwrap();
        assert_eq!(route.stages[stage].name, "Stormhill and Stormveil", "indoors the map decides");

        // Every stage named above exists, and has a boss in the open to be found by.
        for name in (6000..7000).flat_map(|r| stages_in(r * 1000)) {
            let outdoors = |b: &Boss| route.stages[b.stage].name == *name && b.position.is_outdoors();
            assert!(route.bosses.iter().any(outdoors), "{name}");
        }
    }

    #[test]
    fn every_boss_has_its_name_in_the_game() {
        assert!(Route::embedded().bosses.iter().all(|b| b.name_id > 0));
    }

    #[test]
    fn checkpoints_only_ask_for_earlier_bosses() {
        let r = Route::embedded();
        assert_eq!(r.checkpoints.len(), 5);
        for c in &r.checkpoints {
            assert!(!c.needs.is_empty());
            assert!(c.needs.iter().all(|&i| r.bosses[i].stage < c.before_stage), "{}", c.title);
        }
        assert_eq!(r.checkpoints[4].needs.len(), 206);
    }

    #[test]
    fn margit_comes_before_morgott() {
        let r = Route::embedded();
        let at = |flag| r.bosses.iter().position(|b| b.flag == flag).unwrap();
        assert!(at(10000850) < at(11000800));
    }
}
