//! Reads the file of a logo for a title block: an SVG of plain shapes becomes
//! lines and filled areas, and all else becomes a picture in the drawing.

use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use crate::document::types::Vector3;
use crate::document::EntityType;
use resvg::usvg;

use crate::picture;
use crate::strip::strip;
use crate::title_block::block::{Logo, Shape};

const MOST_BYTES: u64 = 20 * 1024 * 1024;
const MOST_PIXELS: u32 = 8000;
/// An SVG with more points stays a picture: a hatch of so many is slow.
const MOST_POINTS: usize = 5000;
/// The long side of the picture made of such an SVG.
const PICTURE: f32 = 2000.0;

// A logo can come from anywhere, so an SVG made to do harm must do none. The
// library that reads it follows links to other files, unpacks without a limit
// and calls itself for each level of nesting.
/// The pixels of all pictures in an SVG together.
const MOST_INNER_PIXELS: u64 = 64_000_000;
const MOST_LEVELS: usize = 1000;
/// Enough for `MOST_LEVELS`.
const STACK: usize = 64 * 1024 * 1024;
/// The memory to draw an SVG, in pictures of its size (16 MB at most).
const MOST_LAYERS: f64 = 64.0;
const MOST_TIME: Duration = Duration::from_secs(10);

/// A logo and what to tell about it.
#[derive(Clone, Debug, PartialEq)]
pub struct LogoFile {
    pub logo: Logo,
    /// What the user should know.
    pub note: Option<String>,
}

pub fn read(path: &Path) -> Result<LogoFile, String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let unread = |error: String| tf!("Cannot read \"{}\": {}", name, error);
    // A device or a pipe may have no end.
    let about = std::fs::metadata(path).map_err(|error| unread(error.to_string()))?;
    if !about.is_file() {
        return Err(unread(t!("the file is damaged").into_owned()));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MOST_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| unread(error.to_string()))?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(t!("The logo file is larger than 20 MB. Use a smaller one.").into_owned());
    }
    from_bytes(&name, bytes).map_err(unread)
}

pub fn from_bytes(name: &str, bytes: Vec<u8>) -> Result<LogoFile, String> {
    let is_svg = name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("svg"));
    if !is_svg {
        return as_picture(bytes, None);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| t!("the file is damaged").into_owned())?;
    if !is_shallow(text) {
        return Err(t!("the logo is too complex").into_owned());
    }
    // A thread cannot be stopped, but the user need not wait for it.
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || send.send(from_svg(&bytes)))
        .map_err(|error| error.to_string())?;
    receive.recv_timeout(MOST_TIME).unwrap_or_else(|error| {
        Err(match error {
            mpsc::RecvTimeoutError::Timeout => t!("the logo is too complex"),
            mpsc::RecvTimeoutError::Disconnected => t!("the file is damaged"),
        }
        .into_owned())
    })
}

/// Whether the elements of an SVG are nested in few enough levels.
fn is_shallow(text: &str) -> bool {
    // Where a tag ends: a value in quotes may hold any sign.
    let end_of = |tag: &str, ends: &[u8]| {
        let mut quote = None;
        tag.bytes().position(|own| match quote {
            Some(open) => {
                if own == open {
                    quote = None;
                }
                false
            }
            None if own == b'"' || own == b'\'' => {
                quote = Some(own);
                false
            }
            None => ends.contains(&own),
        })
    };
    let mut rest = text;
    let mut levels = 0_usize;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        let skip = |end: &str| rest.find(end).map(|at| at + end.len());
        let next = if rest.starts_with("<!--") {
            skip("-->")
        } else if rest.starts_with("<![CDATA[") {
            skip("]]>")
        } else if rest.starts_with("<?") {
            skip("?>")
        } else if rest.starts_with("<!") {
            let end = end_of(rest, b"[>");
            // Elements in the text of an entity would escape the count.
            if end.is_some_and(|end| rest[1..end].contains('<')) {
                return false;
            }
            end.map(|end| end + 1)
        } else {
            let end = end_of(rest, b">");
            if rest.starts_with("</") {
                levels = levels.saturating_sub(1);
            } else if end.is_some_and(|end| !rest[..end].ends_with('/')) {
                levels += 1;
            }
            end.map(|end| end + 1)
        };
        // A tag without an end: the reader says what is wrong with it.
        let Some(next) = next else { break };
        if levels > MOST_LEVELS {
            return false;
        }
        rest = &rest[next..];
    }
    levels <= MOST_LEVELS
}

/// What reads the pictures in an SVG: only those that it holds itself.
/// `left_out` tells whether there were others.
fn inner_pictures(left_out: &Arc<AtomicBool>) -> usvg::ImageHrefResolver<'static> {
    let (linked, held) = (left_out.clone(), left_out.clone());
    let pixels = AtomicU64::new(0);
    usvg::ImageHrefResolver {
        resolve_string: Box::new(move |_, _| {
            linked.store(true, Ordering::Relaxed);
            None
        }),
        resolve_data: Box::new(move |_, data, _| {
            let format = image::guess_format(&data).ok();
            let sides = format.and_then(|format| {
                image::ImageReader::with_format(std::io::Cursor::new(&data[..]), format)
                    .into_dimensions()
                    .ok()
            });
            let small = sides.is_some_and(|(w, h)| {
                let own = u64::from(w) * u64::from(h);
                w.max(h) <= MOST_PIXELS
                    && pixels.fetch_add(own, Ordering::Relaxed) + own <= MOST_INNER_PIXELS
            });
            let picture = match format {
                Some(image::ImageFormat::Png) if small => Some(usvg::ImageKind::PNG(data)),
                Some(image::ImageFormat::Jpeg) if small => Some(usvg::ImageKind::JPEG(data)),
                _ => None,
            };
            if picture.is_none() {
                held.store(true, Ordering::Relaxed);
            }
            picture
        }),
    }
}

/// The most memory that drawing `group` takes at a time, in pictures of `area`.
fn layers(group: &usvg::Group, area: f64) -> f64 {
    let mut inner = 0.0_f64;
    for node in group.children() {
        if let usvg::Node::Group(own) = node {
            inner = inner.max(layers(own, area));
        }
    }
    if !group.should_isolate() {
        return inner;
    }
    let size = group.abs_layer_bounding_box();
    // The library cuts a layer to five times the picture each way.
    let own = (f64::from(size.width()) * f64::from(size.height()) / area).min(25.0);
    // Each step of a filter keeps its result, and a mask and a clip have one.
    let steps: usize = group.filters().iter().map(|own| own.primitives().len()).sum();
    inner + own * (3 + steps) as f64
}

/// Whether `tree` can be drawn with a sensible amount of memory.
fn is_light(tree: &usvg::Tree) -> bool {
    let area = f64::from(tree.size().width()) * f64::from(tree.size().height());
    // A pattern is drawn whole, however little of it shows.
    let patterns = tree.patterns().iter().all(|own| {
        let (rect, t) = (own.rect(), own.transform());
        let scale = f64::from(t.sx * t.sy - t.kx * t.ky).abs();
        f64::from(rect.width()) * f64::from(rect.height()) * scale <= 25.0 * area
    });
    let steps = tree.filters().iter().flat_map(|own| own.primitives());
    let pictures = steps.filter_map(|step| match step.kind() {
        usvg::filter::Kind::Image(own) => Some(own.root()),
        _ => None,
    });
    // These may be in one another, so all of them count.
    let roots = std::iter::once(tree.root())
        .chain(tree.patterns().iter().map(|own| own.root()))
        .chain(tree.masks().iter().map(|own| own.root()))
        .chain(tree.clip_paths().iter().map(|own| own.root()))
        .chain(pictures);
    patterns && roots.map(|own| layers(own, area)).sum::<f64>() <= MOST_LAYERS
}

fn from_svg(bytes: &[u8]) -> Result<LogoFile, String> {
    let left_out = Arc::new(AtomicBool::new(false));
    let mut options = usvg::Options {
        image_href_resolver: inner_pictures(&left_out),
        ..Default::default()
    };
    // To find the fonts of the system takes a moment, and few logos have text.
    if bytes.windows(5).any(|own| own == b"<text") {
        options.fontdb_mut().load_system_fonts();
    }
    let tree = usvg::Tree::from_data(bytes, &options).map_err(|error| error.to_string())?;
    let size = tree.size();
    let size = (f64::from(size.width()), f64::from(size.height()));
    let mut found = Shapes {
        height: size.1,
        // 0.2 % of the width of the logo.
        error: (size.0.max(size.1) * 0.002) as f32,
        points: 0,
        shapes: Vec::new(),
    };
    let lost = left_out
        .load(Ordering::Relaxed)
        .then(|| t!("A picture in this logo is linked or cannot be used. It is left out."));
    if found.group(tree.root()).is_some() && !found.shapes.is_empty() {
        return Ok(LogoFile {
            logo: Logo::from_shapes(&found.shapes, size),
            note: lost.map(|lost| lost.into_owned()),
        });
    }
    if !is_light(&tree) {
        return Err(t!("the logo is too complex").into_owned());
    }
    let note = lost.unwrap_or_else(|| {
        t!("This logo has effects that lines cannot show. It becomes a picture.")
    });
    as_picture(raster(&tree)?, Some(note.into_owned()))
}

fn as_picture(bytes: Vec<u8>, note: Option<String>) -> Result<LogoFile, String> {
    // The size is in the header: a huge picture is refused before it is read.
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let (w, h) = reader
        .into_dimensions()
        .map_err(|error| error.to_string())?;
    if w.max(h) > MOST_PIXELS {
        return Err(tf!("the picture has more than {} pixels on a side", MOST_PIXELS));
    }
    if w == 0 || h == 0 {
        return Err(t!("the picture is empty").into_owned());
    }
    let bytes = strip(&bytes).ok_or_else(|| t!("the file is damaged").into_owned())?;
    let size = (f64::from(w), f64::from(h));
    let frame = picture::frame(
        &bytes,
        Vector3::new(0.0, size.1, 0.0),
        Vector3::new(size.0, 0.0, 0.0),
    )?;
    Ok(LogoFile {
        logo: Logo {
            entities: vec![EntityType::Ole2Frame(Box::new(frame))],
            size,
        },
        note,
    })
}

fn raster(tree: &usvg::Tree) -> Result<Vec<u8>, String> {
    let size = tree.size();
    let scale = PICTURE / size.width().max(size.height());
    let side = |length: f32| ((length * scale).ceil() as u32).max(1);
    let mut pixels = resvg::tiny_skia::Pixmap::new(side(size.width()), side(size.height()))
        .ok_or_else(|| t!("the picture is empty").into_owned())?;
    resvg::render(
        tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    pixels.encode_png().map_err(|error| error.to_string())
}

struct Shapes {
    /// Of the SVG, whose y goes down.
    height: f64,
    error: f32,
    points: usize,
    shapes: Vec<Shape>,
}

type Point = usvg::tiny_skia_path::Point;
/// Points in a row, and whether they close.
type Run = (Vec<(f64, f64)>, bool);

impl Shapes {
    /// Adds the shapes of `group`, or stops at one that lines cannot show.
    fn group(&mut self, group: &usvg::Group) -> Option<()> {
        let plain = group.opacity().get() >= 1.0
            && group.blend_mode() == usvg::BlendMode::Normal
            && group.clip_path().is_none()
            && group.mask().is_none()
            && group.filters().is_empty();
        if !plain {
            return None;
        }
        for node in group.children() {
            match node {
                usvg::Node::Group(group) => self.group(group)?,
                usvg::Node::Path(path) if path.is_visible() => self.path(path)?,
                usvg::Node::Path(_) => {}
                usvg::Node::Text(text) => self.group(text.flattened())?,
                usvg::Node::Image(_) => return None,
            }
        }
        Some(())
    }

    fn path(&mut self, path: &usvg::Path) -> Option<()> {
        let solid = |paint: &usvg::Paint, opacity: usvg::Opacity| match paint {
            usvg::Paint::Color(c) if opacity.get() >= 1.0 => Some([c.red, c.green, c.blue]),
            _ => None,
        };
        let runs = self.outlines(path)?;
        if let Some(fill) = path.fill() {
            let colour = solid(fill.paint(), fill.opacity())?;
            let outlines: Vec<_> = runs
                .iter()
                .map(|(run, _)| run.clone())
                .filter(|run| run.len() > 2)
                .collect();
            // A hatch leaves a hole wherever one outline is in another.
            if fill.rule() == usvg::FillRule::NonZero && !holes_only(&outlines) {
                return None;
            }
            if !outlines.is_empty() {
                self.shapes.push(Shape {
                    outlines,
                    fill: Some(colour),
                    stroke: None,
                });
            }
        }
        if let Some(stroke) = path.stroke() {
            let colour = solid(stroke.paint(), stroke.opacity())?;
            if stroke.dasharray().is_some() {
                return None;
            }
            let transform = path.abs_transform();
            let scale = (transform.sx * transform.sy - transform.kx * transform.ky)
                .abs()
                .sqrt();
            let width = f64::from(stroke.width().get() * scale);
            for closed in [true, false] {
                let outlines: Vec<_> = runs
                    .iter()
                    .filter(|(run, own)| *own == closed && run.len() > 1)
                    .map(|(run, _)| run.clone())
                    .collect();
                if !outlines.is_empty() {
                    self.shapes.push(Shape {
                        outlines,
                        fill: None,
                        stroke: Some((colour, width, closed)),
                    });
                }
            }
        }
        Some(())
    }

    /// The runs of `path` as points, with y up, and whether each closes.
    fn outlines(&mut self, path: &usvg::Path) -> Option<Vec<Run>> {
        use usvg::tiny_skia_path::PathSegment as Segment;
        let data = path.data().clone().transform(path.abs_transform())?;
        let mut runs: Vec<(Vec<Point>, bool)> = Vec::new();
        for segment in data.segments() {
            if let Segment::MoveTo(p) = segment {
                runs.push((vec![p], false));
                continue;
            }
            // A run after a closed one starts where that one did.
            if let Some((run, true)) = runs.last() {
                let start = run[0];
                runs.push((vec![start], false));
            }
            let (run, closed) = runs.last_mut()?;
            let from = *run.last()?;
            match segment {
                Segment::MoveTo(_) => {}
                Segment::LineTo(p) => run.push(p),
                Segment::QuadTo(c, p) => {
                    let mix = |a: Point, b: Point| {
                        Point::from_xy(a.x + (b.x - a.x) * 2. / 3., a.y + (b.y - a.y) * 2. / 3.)
                    };
                    curve(run, [from, mix(from, c), mix(p, c), p], self.error);
                }
                Segment::CubicTo(a, b, p) => curve(run, [from, a, b, p], self.error),
                Segment::Close => *closed = true,
            }
            if self.points + run.len() > MOST_POINTS {
                return None;
            }
        }
        self.points += runs.iter().map(|(run, _)| run.len()).sum::<usize>();
        if self.points > MOST_POINTS {
            return None;
        }
        let height = self.height;
        Some(
            runs.into_iter()
                .map(|(run, closed)| {
                    let mut run: Vec<(f64, f64)> = run
                        .into_iter()
                        .map(|p| (f64::from(p.x), height - f64::from(p.y)))
                        .collect();
                    run.dedup();
                    if closed && run.len() > 1 && run.first() == run.last() {
                        run.pop();
                    }
                    (run, closed)
                })
                .collect(),
        )
    }
}

/// Adds the curve `p` to `run` in steps no further from it than `error`.
fn curve(run: &mut Vec<Point>, p: [Point; 4], error: f32) {
    // The second differences bound how far a chord is from a cubic.
    let bend = |a: Point, b: Point, c: Point| (a.x - 2.0 * b.x + c.x).hypot(a.y - 2.0 * b.y + c.y);
    let most = bend(p[0], p[1], p[2]).max(bend(p[1], p[2], p[3]));
    let steps = (0.75 * most / error).sqrt().ceil().clamp(1.0, 200.0) as usize;
    for n in 1..=steps {
        let t = n as f32 / steps as f32;
        let s = 1.0 - t;
        let weights = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
        let sum = |of: fn(Point) -> f32| weights.iter().zip(p).map(|(w, p)| w * of(p)).sum();
        run.push(Point::from_xy(sum(|p| p.x), sum(|p| p.y)));
    }
}

/// Whether outlines that may lie in one another turn the other way, so that
/// the inner one is a hole by either fill rule.
fn holes_only(outlines: &[Vec<(f64, f64)>]) -> bool {
    let turn = |run: &[(f64, f64)]| -> f64 {
        let next = run.iter().skip(1).chain(run.first());
        run.iter()
            .zip(next)
            .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
            .sum()
    };
    let range = |run: &[(f64, f64)]| {
        run.iter()
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| {
                [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)]
            })
    };
    let runs: Vec<_> = outlines.iter().map(|run| (turn(run), range(run))).collect();
    runs.iter().enumerate().all(|(n, (a, ra))| {
        runs[n + 1..].iter().all(|(b, rb)| {
            let apart = ra[2] <= rb[0] || rb[2] <= ra[0] || ra[3] <= rb[1] || rb[3] <= ra[1];
            apart || (*a > 0.0) != (*b > 0.0)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(body: &str) -> Vec<u8> {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40">{body}</svg>"#)
            .into_bytes()
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(w, h, image::Rgb([200, 20, 20]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn outlines(logo: &Logo) -> (usize, usize) {
        let hatches = logo
            .entities
            .iter()
            .filter(|e| matches!(e, EntityType::Hatch(_)));
        let lines = logo
            .entities
            .iter()
            .filter(|e| matches!(e, EntityType::LwPolyline(_)));
        (hatches.count(), lines.count())
    }

    #[test]
    fn plain_shapes_become_areas_and_lines_the_right_way_up() {
        let file = svg(
            r##"<rect x="10" y="0" width="20" height="10" fill="#c80a0a"/>
            <g transform="scale(2)"><path d="M0 0 L10 10" stroke="black" stroke-width="1"/></g>"##,
        );
        let read = from_bytes("a.SVG", file).unwrap();
        assert_eq!((read.logo.size, read.note), ((80.0, 40.0), None));
        assert_eq!(outlines(&read.logo), (1, 1));
        let EntityType::LwPolyline(line) = &read.logo.entities[1] else {
            panic!("a line");
        };
        assert!((line.constant_width - 2.0).abs() < 1e-5);
        assert!(!line.is_closed);
        let ends: Vec<_> = line
            .vertices
            .iter()
            .map(|v| (v.location.x, v.location.y))
            .collect();
        assert_eq!(ends, [(0.0, 40.0), (20.0, 20.0)]);
        let EntityType::Hatch(hatch) = &read.logo.entities[0] else {
            panic!("an area");
        };
        let crate::document::entities::BoundaryEdge::Polyline(edge) = &hatch.paths[0].edges[0] else {
            panic!("an outline");
        };
        let low = edge.vertices.iter().map(|v| v.y).fold(f64::MAX, f64::min);
        assert_eq!((edge.vertices.len(), low), (4, 30.0));
    }

    #[test]
    fn a_circle_keeps_to_its_curve() {
        let read = from_bytes("a.svg", svg(r#"<circle cx="40" cy="20" r="15"/>"#)).unwrap();
        let EntityType::Hatch(hatch) = &read.logo.entities[0] else {
            panic!("an area");
        };
        let crate::document::entities::BoundaryEdge::Polyline(edge) = &hatch.paths[0].edges[0] else {
            panic!("an outline");
        };
        let points = &edge.vertices;
        for (a, b) in points.iter().zip(points.iter().skip(1)) {
            let middle = ((a.x + b.x) / 2.0 - 40.0).hypot((a.y + b.y) / 2.0 - 20.0);
            assert!((middle - 15.0).abs() < 0.17, "{middle}");
        }
    }

    #[test]
    fn what_lines_cannot_show_becomes_a_picture_with_a_note() {
        let many: String = (0..6000)
            .map(|n| format!("L{} {}", n % 80, n % 39))
            .collect();
        for body in [
            r#"<rect width="9" height="9" opacity="0.5"/>"#.to_string(),
            r#"<rect width="9" height="9" stroke="red" stroke-dasharray="2"/>"#.to_string(),
            r#"<linearGradient id="g"><stop stop-color="red"/><stop offset="1"/></linearGradient>
            <rect width="30" height="30" fill="url(#g)"/>"#
                .to_string(),
            // One square in another, turned the same way: no hole.
            r#"<path d="M0 0H30V30H0Z M5 5H20V20H5Z"/>"#.to_string(),
            format!(r#"<path d="M0 0{many}"/>"#),
            String::new(),
        ] {
            let read = from_bytes("a.svg", svg(&body)).unwrap();
            assert!(read.note.is_some(), "{}", &body[..body.len().min(80)]);
            assert!(matches!(read.logo.entities[..], [EntityType::Ole2Frame(_)]));
            assert_eq!(read.logo.size, (2000.0, 1000.0));
        }
        let hole = from_bytes("a.svg", svg(r#"<path d="M0 0H30V30H0Z M5 5V20H20V5Z"/>"#));
        assert_eq!(outlines(&hole.unwrap().logo), (1, 0));
    }

    #[test]
    fn a_picture_keeps_its_size_and_a_bad_file_says_why() {
        let read = from_bytes("a.png", png(30, 10)).unwrap();
        assert_eq!((read.logo.size, read.note), ((30.0, 10.0), None));
        assert!(from_bytes("a.png", b"no picture".to_vec()).is_err());
        assert!(from_bytes("a.svg", b"no picture".to_vec()).is_err());
        assert!(from_bytes("a.png", png(8001, 1)).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Büro logo.png");
        assert!(read_error(&path).contains("Büro logo.png"));
        std::fs::write(&path, png(4, 4)).unwrap();
        assert!(super::read(&path).is_ok());
    }

    fn embedded(kind: &str, data: &[u8]) -> String {
        const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::new();
        for three in data.chunks(3) {
            let own = |n: usize| u32::from(three.get(n).copied().unwrap_or(0));
            let bits = own(0) << 16 | own(1) << 8 | own(2);
            for n in 0..4 {
                let digit = DIGITS[(bits >> (18 - 6 * n)) as usize & 63];
                text.push(if n > three.len() { '=' } else { digit as char });
            }
        }
        format!(r#"<image width="20" height="20" href="data:image/{kind};base64,{text}"/>"#)
    }

    fn has_picture(read: &LogoFile) -> bool {
        matches!(read.logo.entities[..], [EntityType::Ole2Frame(_)])
    }

    #[test]
    fn an_svg_reads_no_other_file() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("private.png");
        std::fs::write(&secret, png(4, 4)).unwrap();
        let link = secret.to_string_lossy().replace('\\', "/");
        for link in [link.clone(), format!("file://{link}")] {
            let read = from_bytes(
                "a.svg",
                svg(&format!(
                    r#"<rect width="9" height="9"/><image width="20" height="20" href="{link}"/>"#
                )),
            )
            .unwrap();
            assert!(!has_picture(&read), "it read {link}");
            assert!(read.note.is_some(), "it says nothing about {link}");
        }
    }

    #[test]
    fn a_packed_svg_is_not_unpacked() {
        // An empty gzip file is enough: any is refused by its first bytes.
        let packed = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(from_bytes("a.svg", packed).unwrap_err(), "the file is damaged");
    }

    #[test]
    fn pictures_in_an_svg_have_the_same_limits() {
        let small = from_bytes("a.svg", svg(&embedded("png", &png(4, 4)))).unwrap();
        assert!(has_picture(&small));
        let plain = r#"<rect width="9" height="9"/>"#;
        for body in [
            embedded("png", &png(8001, 1)),
            // The name of the kind does not matter, only what it is.
            embedded("jpeg", &png(8001, 1)),
            embedded("svg+xml", &svg(plain)),
            embedded("png", b"no picture"),
        ] {
            let read = from_bytes("a.svg", svg(&format!("{plain}{body}"))).unwrap();
            assert!(!has_picture(&read) && read.note.is_some(), "{}", &body[..70]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_a_file_is_read() {
        // This one never ends.
        assert!(super::read(Path::new("/dev/zero")).is_err());
        assert!(super::read(&std::env::temp_dir()).is_err());
    }

    #[test]
    fn a_hostile_svg_ends_soon() {
        let uses: String = (1..12)
            .map(|n| {
                let one = format!(r##"<use href="#g{}"/>"##, n - 1);
                format!(r#"<g id="g{n}">{}</g>"#, one.repeat(10))
            })
            .collect();
        let uses = format!(r#"<defs><rect id="g0" width="9" height="9"/>{uses}</defs>"#);
        let entities: String = (1..12)
            .map(|n| format!(r#"<!ENTITY e{n} "{}">"#, format!("&e{};", n - 1).repeat(10)))
            .collect();
        let laughs = format!(
            r#"<!DOCTYPE svg [<!ENTITY e0 "ha">{entities}]><svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><text>&e11;</text></svg>"#
        );
        let deep = format!("{}{}", "<g>".repeat(100_000), "</g>".repeat(100_000));
        let entity = r#"<!DOCTYPE svg [<!ENTITY e "<g><g></g></g>">]><svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">&e;</svg>"#;
        let hidden = format!("{}{}", r#"<g id="/>">"#.repeat(5000), "</g>".repeat(5000));
        let masks = format!(
            r#"{}<rect width="80" height="40"/>{}"#,
            r#"<g opacity="0.5">"#.repeat(500),
            "</g>".repeat(500)
        );
        let pattern = r#"<pattern id="p" width="900000" height="900000" patternUnits="userSpaceOnUse">
            <rect width="9" height="9"/></pattern><rect width="80" height="40" fill="url(#p)"/>"#;
        for (what, file) in [
            ("uses", svg(&format!(r##"{uses}<use href="#g11"/>"##))),
            ("entities", laughs.into_bytes()),
            ("entity", entity.as_bytes().to_vec()),
            ("deep", svg(&deep)),
            ("hidden", svg(&hidden)),
            ("layers", svg(&masks)),
            ("pattern", svg(pattern)),
        ] {
            let start = std::time::Instant::now();
            assert!(from_bytes("a.svg", file).is_err(), "{what}");
            assert!(start.elapsed() < MOST_TIME, "{what}");
        }
        let itself = svg(r##"<rect width="9" height="9"/><g id="a"><use href="#a"/></g>"##);
        assert!(from_bytes("a.svg", itself).is_ok());
    }

    #[test]
    #[ignore = "its thread works on after the limit"]
    fn a_slow_svg_is_given_up() {
        let line = r#"<rect width="80" height="40" opacity="0.01" fill="url(#g)"/>"#;
        let slow = format!(
            r#"<radialGradient id="g"><stop/><stop offset="1" stop-color="red"/></radialGradient>{}"#,
            line.repeat(100_000)
        );
        let start = std::time::Instant::now();
        assert_eq!(from_bytes("a.svg", svg(&slow)).unwrap_err(), "the logo is too complex");
        assert!(start.elapsed() < MOST_TIME + Duration::from_secs(2));
    }

    #[test]
    fn an_ordinary_svg_with_effects_still_reads() {
        let file = br##"<?xml version="1.0"?><!-- <g> it's --><!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "x" [
            <!ENTITY ns "http://www.w3.org/2000/svg">]>
            <svg xmlns="&ns;" width="80" height="40">
            <filter id="f"><feGaussianBlur stdDeviation="2" result="b"/><feOffset dx="1"/>
            <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter>
            <clipPath id="c"><circle cx="20" cy="20" r="15"/></clipPath>
            <g opacity="0.8"><g clip-path="url(#c)"><rect width="60" height="30" filter="url(#f)"/></g></g></svg>"##;
        assert!(has_picture(&from_bytes("a.svg", file.to_vec()).unwrap()));
    }

    fn read_error(path: &Path) -> String {
        super::read(path).unwrap_err()
    }
}
