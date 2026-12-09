use crate::desktop::{self, Desktop};
use chrono::Local;
use image::{
    ImageReader, RgbaImage,
    imageops::{self, FilterType},
};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};

#[derive(Default)]
pub struct Capture {
    pub started: u128,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub folder: PathBuf,
    pub portrait: bool,
    pub transparent: bool,
    pub shop: bool,
    pub(crate) full_depth_size: Option<(u32, u32)>,
    pub(crate) signal_color_ready: bool,
}

impl Desktop {
    pub fn export(
        &self,
        scripts: &Path,
        id: &str,
        capture: &Capture,
        pose: Option<&Path>,
    ) -> Result<String, String> {
        self.export_with(
            scripts,
            id,
            capture,
            pose,
            Duration::from_millis(120),
            |_| {},
        )
    }

    pub(crate) fn export_with(
        &self,
        scripts: &Path,
        id: &str,
        capture: &Capture,
        pose: Option<&Path>,
        poll_interval: Duration,
        matched: impl FnOnce(Option<Duration>),
    ) -> Result<String, String> {
        let depth = scripts.join(format!("studio-depth-{id}.hdr"));
        let clothing = scripts.join(format!("studio-depth-{id}-clothing.hdr"));
        let ready = scripts.join(format!("studio-depth-{id}.ready"));
        let quality = scripts.join(format!("studio-quality-{id}.error"));
        let color_ready = scripts.join(format!("studio-color-{id}.ready"));
        let result = (|| {
            let source = desktop::screenshot_folder().map_err(|error| error.to_string())?;
            let start = Instant::now();
            let until = start + Duration::from_secs(45);
            let since = UNIX_EPOCH + Duration::from_millis(capture.started as u64);
            let mut color = None;
            let mut color_wait = None;
            while Instant::now() < until {
                if let Ok(error) = fs::read_to_string(&quality) {
                    return Err(error);
                }
                let status = if capture.transparent {
                    fs::read_to_string(&ready).unwrap_or_default()
                } else {
                    String::new()
                };
                let status = status.trim();
                if !status.is_empty() && status != "ok" {
                    return Err(status.to_owned());
                }
                let depth_ready = !capture.transparent || status == "ok";
                if color.is_none() && (capture.signal_color_ready || depth_ready) {
                    let mut files: Vec<_> = fs::read_dir(&source)
                        .into_iter()
                        .flatten()
                        .filter_map(Result::ok)
                        .filter_map(|file| {
                            let time = file.metadata().ok()?.modified().ok()?;
                            let name = file.file_name().to_string_lossy().to_ascii_lowercase();
                            (time >= since
                                && name.starts_with("highresscreenshot")
                                && name.ends_with(".png"))
                            .then(|| (time, file.path()))
                        })
                        .collect();
                    files.sort_unstable();
                    if let Some((_, path)) = files.iter().find(|(_, path)| complete_png(path)) {
                        color = Some(path.clone());
                        if capture.signal_color_ready {
                            fs::write(&color_ready, []).map_err(|error| error.to_string())?;
                            color_wait = Some(start.elapsed());
                        }
                    }
                }
                if depth_ready {
                    if let Some(path) = color.as_deref() {
                        matched(color_wait);
                        let target = if let Some(pose) = pose {
                            desktop::pose_thumbnail_path(pose)
                        } else {
                            capture.folder.join(format!(
                                "{}-{}.png",
                                capture.name,
                                Local::now().format("%Y%m%d-%H%M%S%3f")
                            ))
                        };
                        save(
                            path,
                            &depth,
                            capture.shop.then_some(clothing.as_path()),
                            &target,
                            capture,
                            pose.is_some(),
                        )
                        .map_err(|error| error.to_string())?;
                        return Ok(target.to_string_lossy().into_owned());
                    }
                }
                thread::sleep(poll_interval);
            }
            Err("Rebirth did not finish the screenshot.".into())
        })();
        for file in [ready, depth, clothing, quality, color_ready] {
            let _ = fs::remove_file(file);
        }
        result
    }
}

fn complete_png(path: &Path) -> bool {
    let check = || -> io::Result<bool> {
        let mut file = fs::File::open(path)?;
        if file.metadata()?.len() < 20 {
            return Ok(false);
        }
        let mut tail = [0; 8];
        file.seek(SeekFrom::End(-8))?;
        file.read_exact(&mut tail)?;
        Ok(&tail[..4] == b"IEND")
    };
    check().unwrap_or(false)
}

pub fn portrait_crop(width: u32, height: u32) -> (u32, u32, u32) {
    let side = width.min(
        (f64::from(height) * (2048. / 2880.))
            .round_ties_even()
            .max(1.) as u32,
    );
    // On narrow or portrait-oriented screens the crop must also fit the height.
    let side = side.min(height);
    let top = (height - side).min((f64::from(height) * (220. / 2880.)).round_ties_even() as u32);
    ((width - side) / 2, top, side)
}

pub(crate) fn save(
    source: &Path,
    depth: &Path,
    clothing: Option<&Path>,
    target: &Path,
    capture: &Capture,
    thumbnail: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let folder = target
        .parent()
        .ok_or_else(|| io::Error::other("Missing capture folder"))?;
    let mut output = tempfile::NamedTempFile::new_in(folder)?;
    if !capture.portrait && !capture.transparent && capture.width == 0 && capture.height == 0 {
        io::copy(&mut fs::File::open(source)?, &mut output)?;
    } else {
        let image = ImageReader::open(source)?.decode()?.into_rgba8();
        let depth_crop = if let Some((width, height)) = capture.full_depth_size {
            let (left, top, side) = portrait_crop(width, height);
            if image.dimensions() != (side, side) {
                return Err(format!(
                    "Rebirth returned {}×{} instead of the requested {}×{} crop.",
                    image.width(),
                    image.height(),
                    side,
                    side
                )
                .into());
            }
            Some((left, top, side, side))
        } else {
            None
        };
        let (left, top, width, height) = if capture.portrait && depth_crop.is_none() {
            let (x, y, size) = portrait_crop(image.width(), image.height());
            (x, y, size, size)
        } else {
            (0, 0, image.width(), image.height())
        };
        let (w, h) = match (capture.width, capture.height) {
            _ if thumbnail => {
                let max = width.max(height).max(320);
                (
                    (width * 320).div_ceil(max).max(1),
                    (height * 320).div_ceil(max).max(1),
                )
            }
            (0, 0) if capture.portrait => (width.min(1024), height.min(1024)),
            (0, 0) => (width, height),
            (w, h)
                if w <= width
                    && h <= height
                    && w <= 8192
                    && h <= 8192
                    && w > 0
                    && h > 0
                    && u64::from(w) * u64::from(height) == u64::from(h) * u64::from(width) =>
            {
                (w, h)
            }
            _ => {
                return Err(
                    "Output dimensions must fit and match the capture aspect ratio.".into(),
                );
            }
        };
        let mut pixels = imageops::crop_imm(&image, left, top, width, height).to_image();
        let output_image = if capture.transparent {
            let dimensions = capture
                .full_depth_size
                .unwrap_or_else(|| image.dimensions());
            let crop = depth_crop.unwrap_or((left, top, width, height));
            let full = read_depth(depth, dimensions, crop)?;
            let mask: Vec<_> = full.iter().map(|&z| z > 0.0 && z < 4096.0).collect();
            if !mask.contains(&true) || !mask.contains(&false) {
                return Err(
                    "The depth pass did not separate the character from the background.".into(),
                );
            }
            if let Some(clothing) = clothing {
                let garment = read_depth(clothing, dimensions, crop)?;
                if !mask
                    .iter()
                    .zip(full.iter().zip(&garment))
                    .any(|(&subject, (a, b))| subject && a == b)
                {
                    return Err("The clothing pass did not contain any visible clothing.".into());
                }
                for (pixel, (&subject, (a, b))) in pixels
                    .pixels_mut()
                    .zip(mask.iter().zip(full.iter().zip(&garment)))
                {
                    if subject && a != b {
                        *pixel = image::Rgba([112, 112, 112, 255]);
                    }
                }
            }
            resample(pixels, &mask, w, h)
        } else if (w, h) == (width, height) {
            pixels
        } else {
            imageops::resize(&pixels, w, h, FilterType::CatmullRom)
        };
        output_image.write_to(&mut output, image::ImageFormat::Png)?;
    }
    if thumbnail {
        output.persist(target)?;
    } else {
        output.persist_noclobber(target)?;
    }
    Ok(())
}

fn read_depth(
    path: &Path,
    expected: (u32, u32),
    crop: (u32, u32, u32, u32),
) -> io::Result<Vec<f32>> {
    let mut file = BufReader::new(fs::File::open(path)?);
    fn line(file: &mut impl BufRead) -> io::Result<String> {
        let mut text = String::new();
        file.take(256).read_line(&mut text)?;
        if !text.ends_with('\n') {
            return Err(io::Error::other("The depth image has an invalid header."));
        }
        Ok(text.trim_end_matches(['\r', '\n']).to_owned())
    }
    if line(&mut file)? != "#?RADIANCE"
        || line(&mut file)? != "FORMAT=32-bit_rle_rgbe"
        || !line(&mut file)?.is_empty()
    {
        return Err(io::Error::other(
            "The depth pass is not a Rebirth Radiance image.",
        ));
    }
    let size = line(&mut file)?;
    let size: Vec<_> = size.split_whitespace().collect();
    let (width, height) = expected;
    if !matches!(size.as_slice(), ["-Y", h, "+X", w] if w.parse::<u32>() == Ok(width) && h.parse::<u32>() == Ok(height))
    {
        return Err(io::Error::other(
            "The depth pass dimensions differ from the color capture.",
        ));
    }
    let (left, top, crop_width, crop_height) = crop;
    let mut mask = Vec::with_capacity((crop_width * crop_height) as usize);
    let mut row = vec![0; width as usize * 4];
    let mut scales = [0.; 256];
    for (exponent, scale) in scales.iter_mut().enumerate().skip(1) {
        *scale = 2_f64.powi(exponent as i32 - 136);
    }
    for y in 0..height {
        scanline(&mut file, &mut row, width as usize)?;
        if y < top || y >= top + crop_height {
            continue;
        }
        for x in left as usize..(left + crop_width) as usize {
            let distance = f64::from(row[x]) * scales[row[3 * width as usize + x] as usize];
            mask.push(distance as f32);
        }
    }
    Ok(mask)
}

fn scanline(file: &mut impl Read, row: &mut [u8], width: usize) -> io::Result<()> {
    let mut header = [0; 4];
    file.read_exact(&mut header)?;
    if header[..2] != [2, 2] || usize::from(u16::from_be_bytes([header[2], header[3]])) != width {
        return Err(io::Error::other("The depth image has an invalid scanline."));
    }
    let mut packet = [0];
    for channel in row.chunks_exact_mut(width) {
        let mut remaining = channel;
        while !remaining.is_empty() {
            file.read_exact(&mut packet)?;
            let repeat = packet[0] > 128;
            let count = if repeat { packet[0] - 128 } else { packet[0] } as usize;
            if count == 0 || count > remaining.len() {
                return Err(io::Error::other("The depth image has an invalid run."));
            }
            let (segment, tail) = remaining.split_at_mut(count);
            if repeat {
                file.read_exact(&mut packet)?;
                segment.fill(packet[0]);
            } else {
                file.read_exact(segment)?;
            }
            remaining = tail;
        }
    }
    Ok(())
}

fn resample(mut pixels: RgbaImage, mask: &[bool], w: u32, h: u32) -> RgbaImage {
    let (width, height) = pixels.dimensions();
    if (width, height) == (w, h) {
        for (pixel, &visible) in pixels.pixels_mut().zip(mask) {
            if visible {
                pixel.0[3] = 255;
            } else {
                pixel.0 = [0; 4];
            }
        }
        return pixels;
    }
    let linear: [f64; 256] = std::array::from_fn(|value| {
        let c = value as f64 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    let encode = |c: f64| {
        let s = if c <= 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1. / 2.4) - 0.055
        };
        (255. * s.clamp(0., 1.)).round_ties_even() as u8
    };
    let step_x = f64::from(width) / f64::from(w);
    let step_y = f64::from(height) / f64::from(h);
    RgbaImage::from_fn(w, h, |x, y| {
        let left = f64::from(x) * step_x;
        let top = f64::from(y) * step_y;
        let right = (f64::from(x + 1) * step_x).min(f64::from(width));
        let bottom = (f64::from(y + 1) * step_y).min(f64::from(height));
        let mut coverage = 0.;
        let mut color = [0.; 3];
        for sy in top as u32..bottom.ceil() as u32 {
            let vertical = f64::from(sy + 1).min(bottom) - f64::from(sy).max(top);
            for sx in left as u32..right.ceil() as u32 {
                if !mask[(sy * width + sx) as usize] {
                    continue;
                }
                let weight = vertical * (f64::from(sx + 1).min(right) - f64::from(sx).max(left));
                coverage += weight;
                for (value, &sample) in color.iter_mut().zip(&pixels.get_pixel(sx, sy).0[..3]) {
                    *value += weight * linear[sample as usize];
                }
            }
        }
        if coverage == 0. {
            return image::Rgba([0; 4]);
        }
        let [r, g, b] = color.map(|sample| encode(sample / coverage));
        image::Rgba([
            r,
            g,
            b,
            (255. * (coverage / (step_x * step_y)).min(1.)).round_ties_even() as u8,
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_export_reads_an_hdr_depth_pass_and_writes_alpha() {
        let files = tempfile::tempdir().unwrap();
        let source = files.path().join("HighresScreenshot00001.png");
        let depth = files.path().join("depth.hdr");
        let target = files.path().join("result.png");
        let pixels = RgbaImage::from_pixel(8, 1, image::Rgba([240, 80, 10, 255]));
        pixels.save(&source).unwrap();
        assert!(complete_png(&source));
        let mut radiance = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 8\n".to_vec();
        radiance.extend([2, 2, 0, 8, 8, 0, 64, 64, 64, 64, 64, 64, 64]);
        radiance.extend([136, 0, 136, 0, 136, 136]);
        fs::write(&depth, &radiance).unwrap();
        let capture = Capture {
            started: 0,
            name: "Tifa".into(),
            width: 0,
            height: 0,
            folder: files.path().to_owned(),
            portrait: false,
            transparent: true,
            shop: false,
            full_depth_size: None,
            signal_color_ready: false,
        };
        save(&source, &depth, None, &target, &capture, false).unwrap();
        let png = image::open(&target).unwrap().into_rgba8();
        assert_eq!(png.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(png.get_pixel(1, 0).0, [240, 80, 10, 255]);

        let pose = files.path().join("pose-example.tsv");
        let thumbnail = desktop::pose_thumbnail_path(&pose);
        fs::write(&thumbnail, "previous thumbnail").unwrap();
        save(&source, &depth, None, &thumbnail, &capture, true).unwrap();
        let png = image::open(&thumbnail).unwrap().into_rgba8();
        assert_eq!(png.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(png.get_pixel(1, 0).0, [240, 80, 10, 255]);
        assert!(source.is_file());

        let clothing = files.path().join("clothing.hdr");
        let shop_target = files.path().join("shop.png");
        let red = radiance.len() - 14;
        radiance[red + 1] = 100;
        fs::write(&clothing, radiance).unwrap();
        let shop = Capture {
            shop: true,
            ..capture
        };
        save(&source, &depth, Some(&clothing), &shop_target, &shop, false).unwrap();
        let png = image::open(shop_target).unwrap().into_rgba8();
        assert_eq!(png.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(png.get_pixel(1, 0).0, [112, 112, 112, 255]);
        assert_eq!(png.get_pixel(2, 0).0, [240, 80, 10, 255]);
    }

    #[test]
    fn depth_resampling_preserves_foreground_color_and_fractional_alpha() {
        let mut pixels = RgbaImage::new(2, 2);
        pixels.put_pixel(0, 0, image::Rgba([200, 70, 20, 255]));
        pixels.put_pixel(1, 0, image::Rgba([0, 220, 255, 255]));
        let output = resample(pixels, &[true, false, false, false], 1, 1);
        assert_eq!(output.get_pixel(0, 0).0, [200, 70, 20, 64]);
        assert_eq!(portrait_crop(5120, 2880), (1536, 220, 2048));
    }
}
