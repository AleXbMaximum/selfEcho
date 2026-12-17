//! Shortcuts on this PC are available even before the device opens or a WebView exists.

use serde::{Deserialize, Serialize};

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::{locations, main_changed, start};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Launchers {
    pub taskbar: bool,
    pub edge: bool,
}

#[cfg(not(windows))]
pub async fn locations(_: &tauri::AppHandle, _: Option<Launchers>) -> Result<Launchers, String> {
    Err("These shortcuts are available on Windows.".into())
}

#[cfg(any(windows, test))]
mod settings {
    use super::*;
    use std::path::Path;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub enum Side {
        Left,
        #[default]
        Right,
        Top,
        Bottom,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Anchor {
        pub side: Side,
        pub fraction: f64,
        // A point on the display lets MonitorFromPoint find it or its nearest replacement.
        pub display: Option<(i32, i32)>,
    }

    impl Default for Anchor {
        fn default() -> Self {
            Self { side: Side::Right, fraction: 0.5, display: None }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Preferences {
        pub locations: Launchers,
        pub anchor: Anchor,
    }

    impl Default for Preferences {
        fn default() -> Self {
            Self { locations: Launchers { taskbar: true, edge: false }, anchor: Anchor::default() }
        }
    }

    impl Preferences {
        pub fn read(path: &Path) -> Result<Self, String> {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
                Err(e) => return Err(format!("Could not read where selfEcho appears. {e}")),
            };
            let saved: Self = serde_json::from_slice(&bytes)
                .map_err(|e| format!("Could not read where selfEcho appears. {e}"))?;
            saved.validate()?;
            Ok(saved)
        }

        pub fn validate(self) -> Result<(), String> {
            if !self.locations.taskbar && !self.locations.edge {
                return Err("Choose at least one place to show selfEcho.".into());
            }
            if !(0.0..=1.0).contains(&self.anchor.fraction) {
                return Err("The saved screen position is outside the screen.".into());
            }
            Ok(())
        }

        pub fn save(self, path: &Path) -> Result<(), String> {
            self.validate()?;
            let bytes = serde_json::to_vec(&self).map_err(|e| e.to_string())?;
            let temp = path.with_extension("tmp");
            std::fs::write(&temp, bytes)
                .and_then(|()| std::fs::rename(temp, path))
                .map_err(|e| format!("Could not save where selfEcho appears. {e}"))
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Area {
        pub x: i32,
        pub y: i32,
        pub width: i32,
        pub height: i32,
    }

    impl Area {
        pub fn towards(self, target: Self, elapsed: f64) -> Self {
            let progress = 1.0 - (1.0 - elapsed.clamp(0.0, 1.0)).powi(3);
            let mix = |a, b| (f64::from(a) + f64::from(b - a) * progress).round() as i32;
            Self {
                x: mix(self.x, target.x),
                y: mix(self.y, target.y),
                width: mix(self.width, target.width),
                height: mix(self.height, target.height),
            }
        }

        pub fn nearest(self, x: i32, y: i32) -> Anchor {
            let (left, top) = (x - self.x, y - self.y);
            let (right, bottom) = (self.width - left, self.height - top);
            let (side, fraction) = if left.min(right) <= top.min(bottom) {
                (
                    if left < right { Side::Left } else { Side::Right },
                    f64::from(top) / f64::from(self.height),
                )
            } else {
                (
                    if top < bottom { Side::Top } else { Side::Bottom },
                    f64::from(left) / f64::from(self.width),
                )
            };
            Anchor {
                side,
                fraction: fraction.clamp(0., 1.),
                display: Some((self.x + self.width / 2, self.y + self.height / 2)),
            }
        }

        pub fn frame(self, anchor: Anchor, size: i32, expanded: bool) -> Self {
            let depth = if expanded { size } else { size / 2 };
            let offset = |length: i32| {
                ((anchor.fraction * f64::from(length)).round() as i32 - size / 2)
                    .clamp(0, length - size)
            };
            match anchor.side {
                Side::Left | Side::Right => Self {
                    x: if anchor.side == Side::Left { self.x } else { self.x + self.width - depth },
                    y: self.y + offset(self.height),
                    width: depth,
                    height: size,
                },
                Side::Top | Side::Bottom => Self {
                    x: self.x + offset(self.width),
                    y: if anchor.side == Side::Top { self.y } else { self.y + self.height - depth },
                    width: size,
                    height: depth,
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{settings::*, Launchers};

    #[test]
    fn animation_stays_on_the_edge_and_can_reverse_between_frames() {
        let area = Area { x: -1200, y: -100, width: 1200, height: 900 };
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let anchor = Anchor { side, ..Anchor::default() };
            let half = area.frame(anchor, 52, false);
            let full = area.frame(anchor, 52, true);
            let midway = half.towards(full, 0.25);
            assert_ne!(midway, half);
            assert_ne!(midway, full);
            assert_eq!(midway.towards(half, 0.), midway);
            assert_eq!(midway.towards(half, 1.2), half);
            assert_eq!(half.towards(full, 1.), full);
            match side {
                Side::Left => assert_eq!(midway.x, area.x),
                Side::Right => assert_eq!(midway.x + midway.width, area.x + area.width),
                Side::Top => assert_eq!(midway.y, area.y),
                Side::Bottom => assert_eq!(midway.y + midway.height, area.y + area.height),
            }
        }
    }

    #[test]
    fn locations_and_position_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launchers.json");
        assert_eq!(Preferences::read(&path).unwrap(), Preferences::default());
        for (taskbar, edge) in [(true, false), (true, true), (false, true), (false, false)] {
            let saved = Preferences {
                locations: Launchers { taskbar, edge },
                anchor: Anchor { side: Side::Top, fraction: 0.25, display: Some((-200, 100)) },
            };
            if taskbar || edge {
                saved.save(&path).unwrap();
                assert_eq!(Preferences::read(&path).unwrap(), saved);
            } else {
                assert!(saved.save(&path).is_err());
                assert!(Preferences::read(&path).unwrap().locations.edge);
            }
        }
        std::fs::write(&path, b"broken").unwrap();
        assert!(Preferences::read(&path).is_err());
    }

    #[test]
    fn half_and_full_icon_stay_on_the_chosen_display() {
        let area = Area { x: -800, y: 20, width: 800, height: 600 };
        for (x, y, side, left, top, width, height) in [
            (-799, 170, Side::Left, -800, 144, 26, 52),
            (-1, 606, Side::Right, -26, 568, 26, 52),
            (-400, 640, Side::Bottom, -426, 594, 52, 26),
            (-785, 2, Side::Top, -800, 20, 52, 26),
        ] {
            let anchor = area.nearest(x, y);
            assert_eq!(anchor.side, side);
            assert_eq!(anchor.display, Some((-400, 320)));
            assert_eq!(area.frame(anchor, 52, false), Area { x: left, y: top, width, height });
            for size in [52, 78, 104] {
                let full = area.frame(anchor, size, true);
                assert_eq!((full.width, full.height), (size, size));
                assert!(full.x >= area.x && full.x + size <= area.x + area.width);
                assert!(full.y >= area.y && full.y + size <= area.y + area.height);
            }
        }
    }
}
