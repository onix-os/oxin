//! Wallpapers: PNG and JPEG, decoded by 0xin itself and cover-scaled to each
//! output.
//!
//! Decoding a photo takes long enough to see — a 20 MP JPEG costs a good
//! part of a second — so it never happens on the compositor's own thread,
//! which draws every frame and moves the pointer. `request` hands the work to
//! one worker thread. It decodes the file once, crops it to each output's
//! shape, scales it to each output's size in pixels, and sends the pictures
//! back through a socket the event loop watches (`handle_ready`), which puts
//! them on screen. Until then the old picture, or the background colour,
//! stays.
//!
//! Every request has a generation, and only the newest counts: the worker
//! skips jobs a newer one has overtaken, and a result that arrives after a
//! newer request is dropped.

use crate::scene;
use crate::state::Server;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageBuffer, ImageReader, Pixel};
use std::env;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::raw::c_void;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The worker, the way to and from it, and which request is the newest.
pub(crate) struct Loader {
    /// Null until the first request starts the worker.
    jobs: Option<mpsc::Sender<Job>>,
    results: Option<mpsc::Receiver<Done>>,
    /// The event loop's end of a socket the worker writes a byte to for
    /// every result, and its source on the event loop.
    wake: Option<UnixStream>,
    source: *mut crate::wl::Source,
    generation: u64,
}

impl Default for Loader {
    fn default() -> Self {
        Self {
            jobs: None,
            results: None,
            wake: None,
            source: ptr::null_mut(),
            generation: 0,
        }
    }
}

/// One output's picture to make: the output (its `wlr_output`, as a number
/// so it can cross threads; matched again on the way back) and its size in
/// pixels.
struct Target {
    output: usize,
    width: u32,
    height: u32,
}

struct Job {
    generation: u64,
    path: PathBuf,
    targets: Vec<Target>,
}

/// A finished picture: `width` x `height` RGBA for `output`.
struct Picture {
    output: usize,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

struct Done {
    generation: u64,
    path: PathBuf,
    /// The pictures, and the size of the image they came from.
    result: Result<(Vec<Picture>, (u32, u32)), String>,
    took: Duration,
}

pub(crate) fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}

/// The part of a `src`-sized image to show on a `dst`-sized output so it
/// covers it with nothing stretched: as much as fits of the output's shape,
/// from the middle. `(x, y, width, height)` in the image.
pub(crate) fn cover_crop(src: (u32, u32), dst: (u32, u32)) -> (u32, u32, u32, u32) {
    let (sw, sh) = (u64::from(src.0.max(1)), u64::from(src.1.max(1)));
    let (dw, dh) = (u64::from(dst.0.max(1)), u64::from(dst.1.max(1)));
    let (w, h) = if sw * dh > sh * dw {
        // Wider than the output: all of its height, the middle of its width.
        (((sh * dw + dh / 2) / dh).clamp(1, sw), sh)
    } else {
        (sw, ((sw * dh + dw / 2) / dw).clamp(1, sh))
    };
    (
        ((sw - w) / 2) as u32,
        ((sh - h) / 2) as u32,
        w as u32,
        h as u32,
    )
}

/// `image` cropped and scaled to cover `width` x `height`, as RGBA bytes.
/// Going down — the usual case, a photo on a screen — it averages the area
/// each pixel covers (`thumbnail`), which is what a large reduction wants
/// and far cheaper than a filter that looks at every source pixel several
/// times.
fn cover(image: &DynamicImage, width: u32, height: u32) -> Vec<u8> {
    match image {
        DynamicImage::ImageRgb8(buffer) => cover_buffer(buffer, width, height),
        DynamicImage::ImageRgba8(buffer) => cover_buffer(buffer, width, height),
        other => cover_buffer(&other.to_rgba8(), width, height),
    }
}

fn cover_buffer<P>(buffer: &ImageBuffer<P, Vec<u8>>, width: u32, height: u32) -> Vec<u8>
where
    P: Pixel<Subpixel = u8> + 'static,
    DynamicImage: From<ImageBuffer<P, Vec<u8>>>,
{
    let (x, y, w, h) = cover_crop(buffer.dimensions(), (width, height));
    let part = buffer.view(x, y, w, h);
    let scaled = if w >= width && h >= height {
        image::imageops::thumbnail(&*part, width, height)
    } else {
        image::imageops::resize(&*part, width, height, FilterType::Triangle)
    };
    DynamicImage::from(scaled).into_rgba8().into_raw()
}

/// Open the file far enough to know it is an image we can read, without
/// decoding it: what `0xinctl wallpaper` can still refuse at once.
fn probe(path: &Path) -> Result<(u32, u32), String> {
    ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?
        .into_dimensions()
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
}

/// The worker's part: decode once, then a picture per output, made once per
/// size.
fn make(job: &Job) -> Result<(Vec<Picture>, (u32, u32)), String> {
    let image = ImageReader::open(&job.path)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|error| format!("cannot open {}: {error}", job.path.display()))?
        .decode()
        .map_err(|error| format!("cannot decode {}: {error}", job.path.display()))?;
    let mut pictures: Vec<Picture> = Vec::with_capacity(job.targets.len());
    for t in &job.targets {
        let pixels = match pictures
            .iter()
            .find(|p| (p.width, p.height) == (t.width, t.height))
        {
            Some(same) => same.pixels.clone(),
            None => cover(&image, t.width, t.height),
        };
        pictures.push(Picture {
            output: t.output,
            width: t.width,
            height: t.height,
            pixels,
        });
    }
    Ok((pictures, image.dimensions()))
}

fn work(jobs: mpsc::Receiver<Job>, results: mpsc::Sender<Done>, mut wake: UnixStream) {
    while let Ok(mut job) = jobs.recv() {
        // Only the newest of whatever piled up while the last one ran.
        while let Ok(newer) = jobs.try_recv() {
            job = newer;
        }
        let start = Instant::now();
        let result = make(&job);
        let done = Done {
            generation: job.generation,
            path: job.path,
            result,
            took: start.elapsed(),
        };
        if results.send(done).is_err() || wake.write_all(&[1]).is_err() {
            return;
        }
    }
}

/// Start the worker and watch for what it sends back. False if it couldn't
/// be started.
unsafe fn start(server: &mut Server) -> bool {
    let Ok((here, there)) = UnixStream::pair() else {
        return false;
    };
    if here.set_nonblocking(true).is_err() {
        return false;
    }
    let (job_tx, job_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("0xin-wallpaper".into())
        .spawn(move || work(job_rx, done_tx, there));
    if spawned.is_err() {
        return false;
    }
    let source = crate::wl::add_readable(
        server.event_loop,
        here.as_raw_fd(),
        handle_ready,
        server as *mut Server as *mut c_void,
    );
    if source.is_null() {
        return false;
    }
    let loader = &mut server.wallpaper;
    loader.jobs = Some(job_tx);
    loader.results = Some(done_rx);
    loader.wake = Some(here);
    loader.source = source;
    true
}

/// Make the configured wallpaper again for every output as it is now: after
/// it changed, an output arrived, or one changed size. The old pictures stay
/// until the new ones are ready. Nothing to do with no wallpaper set.
pub(crate) unsafe fn request(server: &mut Server) {
    let Some(requested) = server.config.wallpaper.clone() else {
        return;
    };
    if server.wallpaper.jobs.is_none() && !start(server) {
        eprintln!("0xin: wallpaper: could not start the decoder thread");
        return;
    }
    server.wallpaper.generation += 1;
    let targets = server
        .outputs
        .iter()
        .filter(|o| o.w > 0 && o.h > 0)
        .map(|o| {
            let scale = f64::from((*o.wlr_output).scale.max(0.1));
            Target {
                output: o.wlr_output as usize,
                width: (f64::from(o.w) * scale).round().max(1.0) as u32,
                height: (f64::from(o.h) * scale).round().max(1.0) as u32,
            }
        })
        .collect::<Vec<_>>();
    if targets.is_empty() {
        return;
    }
    let job = Job {
        generation: server.wallpaper.generation,
        path: expand_home(&requested),
        targets,
    };
    if let Some(jobs) = &server.wallpaper.jobs {
        if jobs.send(job).is_err() {
            eprintln!("0xin: wallpaper: the decoder thread is gone");
        }
    }
}

/// Set the wallpaper on every output, or clear it. A file that isn't there
/// or isn't an image we read is refused here; the picture itself is made in
/// the background (`request`).
pub(crate) unsafe fn set(server: &mut Server, requested: Option<&str>) -> Result<(), String> {
    let Some(requested) = requested else {
        // Anything still being made for the old one is not wanted now.
        server.wallpaper.generation += 1;
        for output in &mut server.outputs {
            if !output.wallpaper.is_null() {
                scene::destroy_image(output.wallpaper);
                output.wallpaper = ptr::null_mut();
                crate::wlr::wlr_output_schedule_frame(output.wlr_output);
            }
        }
        server.config.wallpaper = None;
        return Ok(());
    };
    let path = expand_home(requested);
    let (w, h) = probe(&path)?;
    server.config.wallpaper = Some(requested.to_string());
    request(server);
    eprintln!("0xin: wallpaper = {} ({w}x{h})", path.display());
    Ok(())
}

/// The worker has pictures ready: put the newest on screen.
unsafe extern "C" fn handle_ready(userdata: *mut c_void, _data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    if let Some(wake) = &mut server.wallpaper.wake {
        let mut buf = [0u8; 64];
        loop {
            match wake.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }
    let mut ready = Vec::new();
    if let Some(results) = &server.wallpaper.results {
        while let Ok(done) = results.try_recv() {
            ready.push(done);
        }
    }
    for done in ready {
        if done.generation != server.wallpaper.generation {
            continue;
        }
        match done.result {
            Err(error) => eprintln!("0xin: wallpaper: {error}; keeping the previous one"),
            Ok((pictures, (sw, sh))) => {
                let count = pictures.len();
                for picture in pictures {
                    install(server, picture);
                }
                eprintln!(
                    "0xin: wallpaper ready in {} ms for {count} output(s), from {sw}x{sh}: {}",
                    done.took.as_millis(),
                    done.path.display()
                );
            }
        }
    }
}

/// Put `picture` on its output, if that is still there, in place of what it
/// showed.
unsafe fn install(server: &mut Server, picture: Picture) {
    let Some(index) = server
        .outputs
        .iter()
        .position(|o| o.wlr_output as usize == picture.output)
    else {
        return;
    };
    let o = &server.outputs[index];
    let node = scene::add_image(
        server.tree_bg_fallback,
        o.x,
        o.y,
        o.w,
        o.h,
        picture.width as i32,
        picture.height as i32,
        picture.pixels,
    );
    if node.is_null() {
        eprintln!("0xin: wallpaper: wlroots could not make the picture's scene buffer");
        return;
    }
    let output = &mut server.outputs[index];
    if !output.wallpaper.is_null() {
        scene::destroy_image(output.wallpaper);
    }
    output.wallpaper = node;
    crate::wlr::wlr_output_schedule_frame(output.wlr_output);
}

#[cfg(test)]
mod tests {
    use super::{cover, cover_crop, expand_home};
    use image::{DynamicImage, RgbImage};
    use std::path::PathBuf;

    #[test]
    fn absolute_wallpaper_path_is_unchanged() {
        assert_eq!(
            expand_home("/tmp/wallpaper.png"),
            PathBuf::from("/tmp/wallpaper.png")
        );
    }

    #[test]
    fn a_picture_covers_its_output_from_the_middle() {
        // A 3:2 photo on a 16:9 screen: all of the width, the middle rows.
        assert_eq!(cover_crop((5472, 3648), (1920, 1080)), (0, 285, 5472, 3078));
        // On a portrait screen: all of the height, the middle columns.
        assert_eq!(
            cover_crop((5472, 3648), (1080, 1920)),
            (1710, 0, 2052, 3648)
        );
        // The same shape: all of it.
        assert_eq!(cover_crop((3840, 2160), (1920, 1080)), (0, 0, 3840, 2160));
        // Smaller than the screen: the same rule, scaled up afterwards.
        assert_eq!(cover_crop((800, 800), (1920, 1080)), (0, 175, 800, 450));
    }

    #[test]
    fn a_picture_comes_out_at_the_size_asked_for() {
        let photo = DynamicImage::ImageRgb8(RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        }));
        for (w, h) in [(160, 90), (90, 160), (1280, 720), (600, 400)] {
            assert_eq!(cover(&photo, w, h).len(), (w * h * 4) as usize, "{w}x{h}");
        }
        // Down from a single colour stays that colour, alpha opaque.
        let red =
            DynamicImage::ImageRgb8(RgbImage::from_pixel(500, 300, image::Rgb([200, 10, 10])));
        let px = cover(&red, 50, 50);
        assert_eq!(&px[..4], &[200, 10, 10, 255]);
    }
}
