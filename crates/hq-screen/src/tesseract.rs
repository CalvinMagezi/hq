//! Runs `tesseract` on the computer whose screen it is. Nothing is kept: the picture goes to it
//! through a pipe.

use std::io::{Cursor, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use image::{DynamicImage, GrayImage, ImageFormat, Luma, RgbImage, imageops};

use crate::Fail;

/// Small print reads badly at its own size; a picture narrower than this is doubled first.
const DOUBLE_UNDER: u32 = 2200;
/// How far around a pixel (of the picture at its own size) says what ground it sits on.
const AROUND: u32 = 8;
/// A grey under this, out of 255, is dark or a strong colour.
const DARK: u8 = 160;
const PATIENCE: Duration = Duration::from_secs(20);

fn failed(why: impl std::fmt::Display) -> Fail {
    (
        "read_failed",
        format!("the words on the screen could not be read: {why}"),
    )
}

/// The program, where this computer has one.
pub(crate) fn program() -> Option<&'static str> {
    ["/usr/bin/tesseract", "/usr/local/bin/tesseract"]
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file())
}

/// The picture as dark print on white: each pixel by how far it is from the ground around it. So
/// white letters on a coloured button or a dark panel read like the black text beside them;
/// `tesseract` picks one rule for a whole picture otherwise and misses them.
fn flatten(grey: &GrayImage, around: u32) -> GrayImage {
    let (wide, high) = (grey.width() as usize, grey.height() as usize);
    let around = around as usize;
    // For the pixels above and left of each corner: how many are dark, what those add up to, and
    // what they all add up to.
    let mut sums = vec![[0u64; 3]; (wide + 1) * (high + 1)];
    for (y, row) in grey.as_raw().chunks_exact(wide).enumerate() {
        let mut across = [0u64; 3];
        for (x, v) in row.iter().enumerate() {
            let v64 = u64::from(*v);
            if *v < DARK {
                across[0] += 1;
                across[1] += v64;
            }
            across[2] += v64;
            let above = sums[y * (wide + 1) + x + 1];
            sums[(y + 1) * (wide + 1) + x + 1] = std::array::from_fn(|i| above[i] + across[i]);
        }
    }
    GrayImage::from_fn(grey.width(), grey.height(), |x, y| {
        let (col, row) = (x as usize, y as usize);
        let (left, right) = (col.saturating_sub(around), (col + around + 1).min(wide));
        let (top, bottom) = (row.saturating_sub(around), (row + around + 1).min(high));
        let at = |x: usize, y: usize| sums[y * (wide + 1) + x];
        let (a, b, c, d) = (
            at(right, bottom),
            at(left, top),
            at(right, top),
            at(left, bottom),
        );
        let [dark, in_dark, all]: [u64; 3] = std::array::from_fn(|i| a[i] + b[i] - c[i] - d[i]);
        let area = ((right - left) * (bottom - top)) as u64;
        // The ground is whichever most of the spot is, not the average of both: the letters on a
        // small button would pull an average towards their own shade.
        let ground = match dark * 2 > area {
            true => in_dark / dark,
            false => (all - in_dark) / (area - dark),
        };
        let apart = u64::from(grey.get_pixel(x, y).0[0]).abs_diff(ground);
        Luma([255 - (apart * 2).min(255) as u8])
    })
}

/// Runs `tesseract` over the picture: its table of words, and how much the picture was enlarged.
pub(crate) fn run(program: &str, image: &RgbImage) -> Result<(String, u32), Fail> {
    let scale = if image.width() < DOUBLE_UNDER { 2 } else { 1 };
    let mut grey = DynamicImage::ImageRgb8(image.clone()).into_luma8();
    if scale > 1 {
        grey = imageops::resize(
            &grey,
            grey.width() * scale,
            grey.height() * scale,
            imageops::FilterType::CatmullRom,
        );
    }
    let grey = flatten(&grey, AROUND * scale);
    let mut png = Cursor::new(Vec::new());
    grey.write_to(&mut png, ImageFormat::Png).map_err(failed)?;
    // Sparse text: a screen is scattered labels, not a page. Sauvola (2) judges black from white
    // by what is near, which keeps grey small print.
    let mut child = Command::new(program)
        .args(["stdin", "stdout", "-l", "eng", "--psm", "11"])
        .args(["-c", "thresholding_method=2", "tsv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(failed("no pipe to tesseract"));
    };
    let png = png.into_inner();
    // Both ways at once, so neither side waits on a full pipe.
    let writing = std::thread::spawn(move || stdin.write_all(&png));
    let reading = std::thread::spawn(move || {
        let mut out = String::new();
        stdout.read_to_string(&mut out).map(|_| out)
    });
    let until = Instant::now() + PATIENCE;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed("tesseract took too long"));
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let _ = writing.join();
    let out = reading
        .join()
        .map_err(|_| failed("tesseract's answer was lost"))?
        .map_err(failed)?;
    if !status.success() {
        return Err(failed("tesseract failed"));
    }
    Ok((out, scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Display, ocr::elements};

    #[test]
    fn print_comes_out_dark_on_white_whatever_it_was_drawn_on() {
        // Black print on a light half, white print on a dark half.
        let grey = GrayImage::from_fn(80, 20, |x, y| {
            let print = y == 10 && (x % 8 == 0);
            Luma([match (x < 40, print) {
                (true, false) => 240,
                (true, true) => 10,
                (false, false) => 100,
                (false, true) => 255,
            }])
        });
        let out = flatten(&grey, 8);
        for x in [16, 64] {
            assert_eq!(out.get_pixel(x, 10).0, [0], "print at {x}");
            assert_eq!(out.get_pixel(x + 3, 4).0, [255], "ground beside {x}");
        }
    }

    /// Needs the program: `cargo test -p hq-screen -- --ignored reads_a_real`.
    #[test]
    #[ignore = "needs tesseract installed"]
    fn reads_a_real_picture_of_two_buttons() {
        let program = program().expect("tesseract");
        let picture = image::load_from_memory(include_bytes!("../testdata/buttons.png"))
            .expect("the picture")
            .into_rgb8();
        let (tsv, scale) = run(program, &picture).expect("read");
        let display = Display {
            index: 0,
            x: 0,
            y: 0,
            width: picture.width(),
            height: picture.height(),
            main: true,
        };
        let found = elements(&tsv, scale, &display, picture.dimensions());
        let names: Vec<&str> = found.iter().map(|e| e.name.as_str()).collect();
        assert!(
            ["Sign in", "Cancel", "Build passed in 42s"]
                .iter()
                .all(|wanted| names.contains(wanted)),
            "{names:?}"
        );
    }
}
