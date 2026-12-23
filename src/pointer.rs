//! The mouse, read without touching the game's input.

use hudhook::windows::Win32::Foundation::POINT;
use hudhook::windows::Win32::Graphics::Gdi::ScreenToClient;
use hudhook::windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use hudhook::windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GetClientRect, GetCursorInfo, GetForegroundWindow,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pointer {
    /// In overlay pixels. `None` while another program has the focus.
    pub position: Option<[f32; 2]>,
    /// Pressed since the last frame.
    pub clicked: bool,
    /// The click came from the overlay's own click key.
    pub by_key: bool,
    /// Whether Windows draws a cursor. The game hides it during play.
    pub visible: bool,
}

impl Pointer {
    pub fn is_over(&self, min: [f32; 2], max: [f32; 2]) -> bool {
        self.position.is_some_and(|[x, y]| x >= min[0] && x < max[0] && y >= min[1] && y < max[1])
    }
}

#[derive(Default)]
pub struct Mouse {
    held: bool,
}

impl Mouse {
    /// Whether the button went down since the last call.
    fn press(&mut self, down: bool) -> bool {
        let before = std::mem::replace(&mut self.held, down);
        down && !before
    }

    /// `key_click` is the overlay's own click key. A real click only counts while a cursor is
    /// visible: during play it is an attack.
    pub fn poll(&mut self, focused: bool, key_click: bool, screen: [f32; 2]) -> Pointer {
        const LEFT_BUTTON: i32 = 0x01;
        // SAFETY: reads mouse state only. The top bit means the button is down now.
        let down = focused && unsafe { GetAsyncKeyState(LEFT_BUTTON) } < 0;
        let pressed = self.press(down);
        let Some((position, visible)) = focused.then(|| cursor(screen)).flatten() else {
            return Pointer::default();
        };
        Pointer { position: Some(position), clicked: key_click || (pressed && visible), by_key: key_click, visible }
    }
}

fn cursor(screen: [f32; 2]) -> Option<([f32; 2], bool)> {
    let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    // SAFETY: plain queries that fill the structs passed in.
    unsafe {
        GetCursorInfo(&mut info).ok()?;
        let window = GetForegroundWindow();
        let mut point = POINT { ..info.ptScreenPos };
        ScreenToClient(window, &mut point).ok().ok()?;
        let mut client = Default::default();
        GetClientRect(window, &mut client).ok()?;
        // The game may render at another resolution than its window has.
        let scale = |v: i32, screen: f32, window: i32| v as f32 * screen / window.max(1) as f32;
        let position = [scale(point.x, screen[0], client.right), scale(point.y, screen[1], client.bottom)];
        Some((position, info.flags == CURSOR_SHOWING))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_press_counts_once() {
        let mut mouse = Mouse::default();
        let presses = [false, true, true, false, true, false, false, true].map(|down| mouse.press(down));
        assert_eq!(presses, [false, true, false, false, true, false, false, true]);
    }

    #[test]
    fn hits_only_inside_the_rectangle() {
        let p = Pointer { position: Some([10.0, 20.0]), ..Default::default() };
        assert!(p.is_over([10.0, 20.0], [11.0, 21.0]));
        assert!(!p.is_over([0.0, 0.0], [10.0, 30.0]));
        assert!(!Pointer::default().is_over([0.0, 0.0], [99.0, 99.0]));
    }
}
