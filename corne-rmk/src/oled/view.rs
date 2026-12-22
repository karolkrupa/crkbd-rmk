//! Ekran stanu rysowany bez sprzętu i bez zależności, więc testowalny na komputerze:
//! `rustc --test --edition 2021 src/oled/view.rs -o /tmp/view && /tmp/view`
//!
//! Wygląd jak w ekranie "glance" z modułu zmk-portrait-oled (ZMK): ekran pionowy 64x128.

/// Kolumny i strony RAM-u sterownika (panel poziomy, 128x64).
pub const COLUMNS: usize = 128;
pub const PAGES: usize = 8;

const PORTRAIT_WIDTH: usize = 64;
const PORTRAIT_HEIGHT: usize = 128;

/// Ramka w układzie RAM-u sterownika: bit `k` bajtu to wiersz `strona * 8 + k`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Frame(pub [[u8; COLUMNS]; PAGES]);

impl Frame {
    pub const fn new() -> Self {
        Self([[0; COLUMNS]; PAGES])
    }

    /// Zapala piksel ekranu pionowego: kolumna RAM = `py`, wiersz RAM = `63 - px`.
    fn set(&mut self, px: usize, py: usize) {
        if px < PORTRAIT_WIDTH && py < PORTRAIT_HEIGHT {
            let row = PORTRAIT_WIDTH - 1 - px;
            self.0[row / 8][py] |= 1 << (row % 8);
        }
    }

    fn clear(&mut self, px: usize, py: usize) {
        if px < PORTRAIT_WIDTH && py < PORTRAIT_HEIGHT {
            let row = PORTRAIT_WIDTH - 1 - px;
            self.0[row / 8][py] &= !(1 << (row % 8));
        }
    }

    fn fill(&mut self, x: usize, y: usize, width: usize, height: usize) {
        for py in y..y + height {
            for px in x..x + width {
                self.set(px, py);
            }
        }
    }

    /// Ikona 5x5, bit 4 to lewa kolumna.
    fn icon(&mut self, x: usize, y: usize, rows: &[u8; 5]) {
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if bits & (0x10 >> rx) != 0 {
                    self.set(x + rx, y + ry);
                }
            }
        }
    }

    /// Tekst czcionką 5x7, 6 px na znak.
    fn text(&mut self, x: usize, y: usize, text: &[u8]) {
        for (i, &c) in text.iter().enumerate() {
            let glyph = glyph(c);
            for bit in 0..35 {
                if glyph[bit / 8] & (0x80 >> (bit % 8)) != 0 {
                    self.set(x + 6 * i + bit % 5, y + bit / 5);
                }
            }
        }
    }
}

/// Potrzebne znaki z font_5x7.c: 35 bitów wierszami, od najstarszego.
fn glyph(c: u8) -> [u8; 5] {
    match c {
        b'0' => [0x74, 0x67, 0x5c, 0xc5, 0xc0],
        b'1' => [0x23, 0x08, 0x42, 0x11, 0xc0],
        b'2' => [0x74, 0x42, 0x22, 0x23, 0xe0],
        b'3' => [0xf8, 0x88, 0x20, 0xc5, 0xc0],
        b'4' => [0x11, 0x95, 0x2f, 0x88, 0x40],
        b'5' => [0xfc, 0x3c, 0x10, 0xc5, 0xc0],
        b'6' => [0x32, 0x21, 0xe8, 0xc5, 0xc0],
        b'7' => [0xf8, 0x44, 0x44, 0x21, 0x00],
        b'8' => [0x74, 0x62, 0xe8, 0xc5, 0xc0],
        b'9' => [0x74, 0x62, 0xf0, 0x89, 0x80],
        b'-' => [0x00, 0x01, 0xf0, 0x00, 0x00],
        b'B' => [0xf4, 0x63, 0xe8, 0xc7, 0xc0],
        b'S' => [0x7c, 0x20, 0xe0, 0x87, 0xc0],
        b'T' => [0xf9, 0x08, 0x42, 0x10, 0x80],
        b'U' => [0x8c, 0x63, 0x18, 0xc5, 0xc0],
        _ => [0; 5],
    }
}

#[derive(Clone, Copy)]
pub struct Battery {
    /// `None`, dopóki poziom nie jest znany.
    pub level: Option<u8>,
    pub charging: bool,
}

impl Battery {
    pub const UNKNOWN: Self = Self {
        level: None,
        charging: false,
    };
}

#[derive(Clone, Copy)]
pub enum Output {
    Usb,
    Bluetooth { profile: u8, connected: bool },
}

#[derive(Clone, Copy)]
pub struct State {
    pub left: Battery,
    pub right: Battery,
    pub right_connected: bool,
    pub output: Output,
}

/// Baterie obu połówek i wyjście.
pub fn render(state: &State) -> Frame {
    let mut frame = Frame::new();

    battery(&mut frame, 0, 1, state.left);
    if state.right_connected {
        battery(&mut frame, 33, 1, state.right);
    } else {
        disconnected_battery(&mut frame, 33, 1);
    }
    output(&mut frame, 11, state.output);
    frame
}

/// Obrys 11x7 z biegunem.
fn battery_outline(frame: &mut Frame, x: usize, y: usize) {
    frame.fill(x, y, 11, 7);
    for py in y + 1..y + 6 {
        for px in x + 1..x + 10 {
            frame.clear(px, py);
        }
    }
    frame.fill(x + 11, y + 2, 1, 3);
}

/// Przekreślony obrys, bez liczby.
fn disconnected_battery(frame: &mut Frame, x: usize, y: usize) {
    battery_outline(frame, x, y);
    // Linia od (x + 10, y) do (x, y + 6).
    for dx in 0..=10 {
        frame.set(x + 10 - dx, y + (dx * 6 + 5) / 10);
    }
}

fn battery(frame: &mut Frame, x: usize, y: usize, battery: Battery) {
    battery_outline(frame, x, y);

    if battery.charging {
        frame.icon(x + 3, y + 1, &[0x02, 0x04, 0x0E, 0x04, 0x08]);
    } else if let Some(level) = battery.level {
        // Wypełnienie w szachownicę, 0-7 kolumn.
        let fill = (usize::from(level.min(100)) * 7 + 50) / 100;
        for j in 0..3 {
            for i in (j % 2..fill).step_by(2) {
                frame.set(x + 2 + i, y + 2 + j);
            }
        }
    } else {
        frame.fill(x + 4, y + 3, 3, 1);
    }

    match battery.level.map(|level| level.min(100)) {
        None => frame.text(x + 13, y, b"--"),
        Some(level) => {
            let digits = [b'0' + level / 100, b'0' + level / 10 % 10, b'0' + level % 10];
            let skip = match level {
                0..=9 => 2,
                10..=99 => 1,
                _ => 0,
            };
            frame.text(x + 13, y, &digits[skip..]);
        }
    }
}

/// Ikona stanu (pełne koło: połączony, pierścień: nie) i "USB" albo "BT<profil>".
fn output(frame: &mut Frame, y: usize, output: Output) {
    const DISC: [u8; 5] = [0x0E, 0x1F, 0x1F, 0x1F, 0x0E];
    const RING: [u8; 5] = [0x0E, 0x11, 0x11, 0x11, 0x0E];

    match output {
        Output::Usb => {
            frame.icon(0, y + 1, &DISC);
            frame.text(8, y, b"USB");
        }
        Output::Bluetooth { profile, connected } => {
            frame.icon(0, y + 1, if connected { &DISC } else { &RING });
            frame.text(8, y, &[b'B', b'T', b'0' + profile.wrapping_add(1) % 10]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Frame {
        fn get(&self, px: usize, py: usize) -> bool {
            let row = 63 - px;
            self.0[row / 8][py] & (1 << (row % 8)) != 0
        }

        /// Wiersze ekranu pionowego jako tekst, jak w plikach z testdata/.
        fn rows(&self, count: usize) -> Vec<String> {
            (0..count)
                .map(|py| (0..64).map(|px| if self.get(px, py) { '#' } else { '.' }).collect())
                .collect()
        }
    }

    fn assert_rows(frame: &Frame, golden: &str, count: usize) {
        let expected: Vec<&str> = golden.lines().take(count).collect();
        let actual = frame.rows(count);
        assert_eq!(expected.len(), count);
        assert!(
            actual == expected,
            "expected:\n{}\nactual:\n{}",
            expected.join("\n"),
            actual.join("\n")
        );
    }

    fn state() -> State {
        State {
            left: Battery {
                level: Some(100),
                charging: true,
            },
            right: Battery {
                level: Some(45),
                charging: true,
            },
            right_connected: true,
            output: Output::Usb,
        }
    }

    /// Podglądy ZMK mają poniżej wiersza 20 WPM i warstwę, których tu nie ma.
    #[test]
    fn full_view_matches_zmk_preview() {
        let frame = render(&state());
        assert_rows(&frame, include_str!("testdata/glance_full.txt"), 20);
        assert!(frame.rows(128)[20..].iter().all(|row| !row.contains('#')));
    }

    #[test]
    fn disconnected_right_half() {
        let mut s = state();
        s.right_connected = false;
        let rows = render(&s).rows(8);
        let right: Vec<&str> = rows[1..].iter().map(|row| &row[33..]).collect();
        assert_eq!(
            right,
            [
                "###########....................",
                "#.......###....................",
                "#.....##..##...................",
                "#....#....##...................",
                "#..##.....##...................",
                "###.......#....................",
                "###########....................",
            ]
        );
    }

    #[test]
    fn pixel_mapping() {
        // (px, py) -> (strona, bit, kolumna)
        for (px, py, page, bit, column) in [
            (0, 0, 7, 7, 0),
            (63, 0, 0, 0, 0),
            (0, 127, 7, 7, 127),
            (63, 127, 0, 0, 127),
            (10, 20, 6, 5, 20),
            (31, 116, 4, 0, 116),
        ] {
            let mut frame = Frame::new();
            frame.set(px, py);
            let mut expected = Frame::new();
            expected.0[page][column] = 1 << bit;
            assert!(frame == expected, "({px}, {py})");
        }
    }
}
