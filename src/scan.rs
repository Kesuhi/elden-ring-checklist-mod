//! Finds code in the game by byte signature, so small patches do not break the mod.

/// A signature such as `48 8B 05 ?? ?? ?? ?? 48`, where `??` matches any byte.
pub struct Pattern(Vec<Option<u8>>);

impl Pattern {
    pub fn new(text: &str) -> Self {
        Self(
            text.split_whitespace()
                .map(|t| (t != "??").then(|| u8::from_str_radix(t, 16).expect("hex byte")))
                .collect(),
        )
    }

    /// Offset of the match, or `None` if there is no match or more than one.
    pub fn find_unique(&self, code: &[u8]) -> Option<usize> {
        let first = self.0[0].expect("a pattern starts with a fixed byte");
        let mut hits =
            code.windows(self.0.len()).enumerate().filter(|(_, w)| w[0] == first && self.matches(w)).map(|(i, _)| i);
        let hit = hits.next()?;
        hits.next().is_none().then_some(hit)
    }

    fn matches(&self, window: &[u8]) -> bool {
        self.0.iter().zip(window).all(|(p, b)| p.is_none_or(|p| p == *b))
    }
}

/// Virtual address and size of each executable section, from the headers of a PE image.
pub fn code_sections(headers: &[u8]) -> Vec<(usize, usize)> {
    let u16_at = |o: usize| Some(u16::from_le_bytes(headers.get(o..o + 2)?.try_into().ok()?));
    let u32_at = |o: usize| Some(u32::from_le_bytes(headers.get(o..o + 4)?.try_into().ok()?));
    let parse = || {
        let pe = u32_at(0x3C)? as usize;
        let table = pe + 24 + u16_at(pe + 20)? as usize;
        let mut sections = Vec::new();
        for i in 0..u16_at(pe + 6)? as usize {
            let s = table + i * 40;
            const EXECUTABLE: u32 = 0x2000_0000;
            if u32_at(s + 36)? & EXECUTABLE != 0 {
                sections.push((u32_at(s + 12)? as usize, u32_at(s + 8)? as usize));
            }
        }
        Some(sections)
    };
    parse().unwrap_or_default()
}

/// Target of a RIP-relative instruction whose 4-byte displacement ends the instruction.
pub fn rip_target(instruction: usize, displacement_at: usize, displacement: i32) -> usize {
    (instruction + displacement_at + 4).wrapping_add_signed(displacement as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_unique_match_with_wildcards() {
        let p = Pattern::new("48 ?? 05");
        assert_eq!(p.find_unique(&[0, 0x48, 9, 5, 0]), Some(1));
        assert_eq!(p.find_unique(&[0x48, 1, 5, 0x48, 2, 5]), None, "ambiguous");
        assert_eq!(p.find_unique(&[1, 2, 3, 4]), None);
    }

    #[test]
    fn resolves_rip_relative_targets_both_ways() {
        assert_eq!(rip_target(0x1000, 3, 0x20), 0x1027);
        assert_eq!(rip_target(0x1000, 3, -7), 0x1000);
    }
}
