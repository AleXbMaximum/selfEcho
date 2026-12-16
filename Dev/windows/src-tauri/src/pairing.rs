//! The QR code of an invitation.

use qrcode::{Color, QrCode};
use std::fmt::Write;

/// Light modules scanners need around the code, in modules.
const QUIET_ZONE: usize = 4;

/// An SVG that scales to the box it is put in: dark modules in `currentColor`, nothing behind
/// them, so the window chooses both colors.
pub fn qr_svg(link: &str) -> Result<String, String> {
    let code = QrCode::new(link.as_bytes())
        .map_err(|e| format!("Could not make a QR code of the invitation: {e}"))?;
    let width = code.width();
    let colors = code.to_colors();
    let mut path = String::new();
    for (y, row) in colors.chunks(width).enumerate() {
        let mut x = 0;
        while x < width {
            if row[x] == Color::Light {
                x += 1;
                continue;
            }
            let run = row[x..].iter().take_while(|&&color| color == Color::Dark).count();
            write!(path, "M{} {}h{run}v1h-{run}z", x + QUIET_ZONE, y + QUIET_ZONE)
                .expect("writing to a String");
            x += run;
        }
    }
    let side = width + 2 * QUIET_ZONE;
    Ok(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}" shape-rendering="crispEdges"><path fill="currentColor" d="{path}"/></svg>"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dark modules the path draws, read back from its runs.
    fn drawn(svg: &str, side: usize) -> Vec<bool> {
        let path = svg.split(" d=\"").nth(1).and_then(|rest| rest.split('"').next()).expect("d");
        let mut dark = vec![false; side * side];
        for run in path.split('M').filter(|run| !run.is_empty()) {
            let numbers: Vec<usize> = run
                .split(|c: char| !c.is_ascii_digit())
                .filter(|number| !number.is_empty())
                .map(|number| number.parse().expect("a number"))
                .collect();
            let [x, y, length, ..] = numbers[..] else { panic!("a run: {run}") };
            dark[y * side + x..y * side + x + length].fill(true);
        }
        dark
    }

    #[test]
    fn the_svg_draws_every_dark_module_and_scales() {
        let link = "selfecho://join?code=123456&device=0123456789abcdef&at=192.168.1.20:41234";
        let svg = qr_svg(link).expect("a QR code");
        let code = QrCode::new(link.as_bytes()).expect("the same code");
        let side = code.width() + 2 * QUIET_ZONE;
        assert!(svg.contains(&format!(r#"viewBox="0 0 {side} {side}""#)), "scales to its box");
        assert!(!svg.contains("width=") && !svg.contains("height="), "no fixed size");
        let mut expected = vec![false; side * side];
        for (index, color) in code.to_colors().into_iter().enumerate() {
            let (x, y) = (index % code.width() + QUIET_ZONE, index / code.width() + QUIET_ZONE);
            expected[y * side + x] = color == Color::Dark;
        }
        assert!(drawn(&svg, side) == expected, "the drawn modules are the code's dark ones");
    }
}
