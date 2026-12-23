//! The boss route: stages, bosses and checkpoints, parsed from the embedded data files.

use std::collections::HashMap;

const ROUTE: &str = include_str!("../data/route.txt");
const POSITIONS: &str = include_str!("../data/positions.csv");
const ENTRANCES: &str = include_str!("../data/entrances.csv");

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

impl Route {
    pub fn embedded() -> Self {
        Self::parse(ROUTE, POSITIONS, ENTRANCES).expect("the embedded route is covered by tests")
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
            let indoors = !matches!(b.position.area, 60 | 61) || b.flag == 2052430800;
            assert_eq!(b.entrance.is_some(), indoors, "{}", b.name);
            if let Some(e) = b.entrance {
                // The Chapel of Anticipation is only reached from the Four Belfries.
                assert_eq!(e.position.layer_mask, b.position.layer_mask, "{}", b.name);
                assert!(e.place_id > 0 && e.position != b.position, "{}", b.name);
            }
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
