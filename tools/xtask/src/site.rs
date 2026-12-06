//! Tests of piqueld.dev's page, `apps/site/index.html`.

use std::fs;
use std::path::Path;

/// The eight bytes every PNG file starts with.
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// An `<img>` or `<source>` of the page that declares its size.
struct Picture {
    /// The file it shows, relative to `apps/site`: its `src`, or the first
    /// URL of its `srcset`.
    file: String,
    /// Its `width` attribute, in CSS pixels.
    width: u32,
    /// Its `height` attribute, in CSS pixels.
    height: u32,
}

impl Picture {
    /// The pictures of `page` that declare a `width` or a `height`. Panics,
    /// naming the element, on one whose file, width or height isn't a
    /// double-quoted attribute.
    fn all(page: &str) -> impl Iterator<Item = Self> {
        page.split('<').filter_map(|tag| {
            let tag = tag.split_once('>')?.0.replace(char::is_whitespace, " ");
            let name = tag.split(' ').next()?;
            let sized = tag.contains(" width=") || tag.contains(" height=");
            if !(name.eq_ignore_ascii_case("img") || name.eq_ignore_ascii_case("source")) || !sized
            {
                return None;
            }
            Some(Self::read(&tag).unwrap_or_else(|| {
                panic!("<{tag}> declares a size, but not as a double-quoted file, width and height")
            }))
        })
    }

    /// The picture `tag`, the text between `<` and `>` with its whitespace
    /// made spaces, declares, if it gives its file, `width` and `height` in
    /// double quotes. Panics, naming the value, on a size that isn't a
    /// number.
    fn read(tag: &str) -> Option<Self> {
        let attribute = |name: &str| {
            let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
            Some(rest.split_once('"')?.0)
        };
        let size = |name: &str| {
            attribute(name).map(|value| {
                value
                    .parse()
                    .unwrap_or_else(|error| panic!("{name}=\"{value}\" is no size: {error}"))
            })
        };
        let file = attribute("srcset")
            .and_then(|set| set.split(',').next()?.split_whitespace().next())
            .or_else(|| attribute("src"))?;
        Some(Self {
            file: file.trim_start_matches('/').to_owned(),
            width: size("width")?,
            height: size("height")?,
        })
    }

    /// The width and height, in pixels, of its PNG file in `site`. Panics on
    /// a file that doesn't read or isn't a PNG.
    fn pixels(&self, site: &Path) -> (u32, u32) {
        let path = site.join(&self.file);
        let png =
            fs::read(&path).unwrap_or_else(|error| panic!("reading {}: {error}", path.display()));
        let number = |at: usize| {
            png.get(at..at + 4)
                .and_then(|bytes| bytes.try_into().ok())
                .map(u32::from_be_bytes)
        };
        let header = png.starts_with(PNG_SIGNATURE) && png.get(12..16) == Some(b"IHDR".as_slice());
        match (header, number(16), number(20)) {
            (true, Some(width), Some(height)) => (width, height),
            _ => panic!("`{}` is not a PNG", self.file),
        }
    }

    /// What is wrong with the size it declares, if it isn't a third of its
    /// file's in `site`.
    fn mismatch(&self, site: &Path) -> Option<String> {
        let (width, height) = self.pixels(site);
        if !width.is_multiple_of(3) || !height.is_multiple_of(3) {
            return Some(format!(
                "{} is {width}×{height} pixels, not a multiple of three, so no CSS size matches it",
                self.file
            ));
        }
        ((self.width * 3, self.height * 3) != (width, height)).then(|| {
            format!(
                "{} is {width}×{height} pixels: give it width=\"{}\" height=\"{}\", not {}×{}",
                self.file,
                width / 3,
                height / 3,
                self.width,
                self.height
            )
        })
    }
}

#[test]
fn pictures_declare_a_third_of_their_pixel_size() {
    let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/site");
    let page = fs::read_to_string(site.join("index.html")).expect("the page reads");
    let pictures: Vec<_> = Picture::all(&page).collect();
    assert!(!pictures.is_empty(), "the page declares no picture's size");
    let wrong: Vec<_> = pictures
        .iter()
        .filter_map(|picture| picture.mismatch(&site))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
